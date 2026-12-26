use super::*;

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
