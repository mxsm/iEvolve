use super::*;

#[test]
fn line_stats_use_only_the_requested_snapshot_pair() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("project");
    fs::create_dir(&project)?;
    let mut ws = Workspace::open(&project, &dir.path().join("shadow"))?;
    let file = Path::new("code");
    let path = project.join(file);
    let empty = ws.snapshot()?;
    assert_eq!(ws.line_stats(empty, empty, file)?, None);
    fs::write(&path, "a\r\nb\nend")?;
    let start = ws.snapshot()?;
    fs::write(&path, "a\r\nfirst\nend")?;
    ws.snapshot()?;
    fs::write(&path, "a\r\nsecond\nend")?;
    let finish = ws.snapshot()?;
    fs::write(&path, "a\r\nb\nend")?;
    let reverted = ws.snapshot()?;
    fs::write(&path, "unrelated")?;
    assert_eq!(ws.line_stats(empty, start, file)?, Some((3, 0)));
    assert_eq!(ws.line_stats(start, finish, file)?, Some((1, 1)));
    assert_eq!(ws.line_stats(start, reverted, file)?, Some((0, 0)));
    assert_eq!(ws.line_stats(start, empty, file)?, Some((0, 3)));
    assert!(ws.line_stats("0".repeat(40).parse()?, start, file).is_err());
    assert!(ws.line_stats(empty, finish, Path::new("../code")).is_err());
    Ok(())
}

#[test]
fn line_stats_omit_binary_and_over_budget_files() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("project");
    fs::create_dir(&project)?;
    let mut ws = Workspace::open(&project, &dir.path().join("shadow"))?;
    let start = ws.snapshot()?;
    fs::write(project.join("binary"), [b'a', 0])?;
    fs::write(project.join("invalid"), [255])?;
    fs::write(project.join("lines"), "\n".repeat(4097))?;
    fs::write(project.join("large"), "a".repeat(256 * 1024 + 1))?;
    let end = ws.snapshot()?;
    for file in ["binary", "invalid", "lines"] {
        assert_eq!(ws.line_stats(start, end, Path::new(file))?, None);
    }
    assert!(matches!(
        ws.line_stats(start, end, Path::new("large")),
        Err(Error::Rejected)
    ));
    Ok(())
}

#[test]
fn a_stale_index_cannot_drop_other_changes_or_restore_another_project() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let shadow = dir.path().join("shadow.git");
    let project = dir.path().join("work");
    let other = dir.path().join("other");
    fs::create_dir(&project)?;
    fs::create_dir(&other)?;
    let mut first = Workspace::open(&project, &shadow)?;
    let a = first.snapshot()?;
    assert!(Workspace::open(&other, &shadow).is_err());
    fs::create_dir(project.join("src"))?;
    fs::write(project.join("src/item"), b"changed")?;
    let mut second = Workspace::open(&project, &shadow)?;
    let b = second.snapshot()?;
    assert_eq!(first.snapshot()?, b);
    fs::remove_file(project.join("src/item"))?;
    fs::remove_dir(project.join("src"))?;
    let c = first.snapshot()?;
    assert!(first.diff(a, c)?.is_empty());
    assert_eq!(first.diff(b, c)?[0].kind, ChangeKind::Deleted);
    first.restore_file(b, Path::new("src/item"))?;
    assert_eq!(fs::read(project.join("src/item"))?, b"changed");
    Ok(())
}

#[test]
fn refuses_links_and_multiple_names_for_the_same_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let p = dir.path().join("one");
    fs::write(&p, b"unchanged")?;
    open_file(&p)?;
    fs::hard_link(&p, dir.path().join("two"))?;
    assert!(open_file(&p).is_err());
    Ok(())
}

#[test]
fn refuses_overlapping_storage_and_restores_only_explicit_paths() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("project");
    fs::create_dir(&project)?;
    let shadow = dir.path().join("shadow.git");
    assert!(Workspace::open(&project, &project.join("bad")).is_err());
    assert!(!project.join("bad").exists());
    fs::write(project.join("data"), b"before")?;
    let mut ws = Workspace::open(&project, &shadow)?;
    let snap = ws.snapshot()?;
    assert!(ws.copy(snap, &project.join("copy")).is_err());
    assert!(ws.copy(snap, &shadow.join("copy")).is_err());
    fs::write(project.join("data"), b"after")?;
    fs::write(project.join(".gitignore"), b"data\n")?;
    assert!(matches!(
        ws.restore_file(snap, Path::new("data")),
        Err(Error::Ignored)
    ));
    assert_eq!(fs::read(project.join("data"))?, b"after");
    assert!(
        ws.restore_file(snap, Path::new("../shadow.git/HEAD"))
            .is_err()
    );
    assert!(ws.restore_file(snap, Path::new(".git/config")).is_err());
    let id = snap.to_string();
    drop(ws);
    fs::write(project.join(".gitignore"), b"")?;
    let reopened = Workspace::open(&project, &shadow)?;
    reopened.restore_file(id.parse()?, Path::new("data"))?;
    assert_eq!(fs::read(project.join("data"))?, b"before");
    Ok(())
}
