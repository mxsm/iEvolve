use std::{
    fs,
    path::{Path, PathBuf},
};

use ievolve_workspace::{Error, Workspace};

type Test = Result<(), Box<dyn std::error::Error>>;

fn setup(root: &Path) -> Result<(PathBuf, Workspace), Box<dyn std::error::Error>> {
    let project = root.join("project");
    fs::create_dir(&project)?;
    fs::write(project.join(".gitignore"), "ignored/\n*.log\n")?;
    let workspace = Workspace::open(&project, &root.join("shadow"))?;
    Ok((project, workspace))
}

#[test]
fn long_paths_fail_closed_without_replacing_an_incomplete_repository() -> Test {
    let tmp = tempfile::tempdir()?;
    let state = tmp
        .path()
        .join("profile with spaces")
        .join("p".repeat(84))
        .join("a".repeat(64));
    fs::create_dir_all(&state)?;
    assert!(state.as_os_str().len() > 170);
    let project = tmp.path().join("project");
    fs::create_dir(&project)?;
    fs::write(project.join("test"), b"ok")?;
    let shadow = state.join("shadow");
    match Workspace::open(&project, &shadow) {
        Ok(mut ws) => {
            let snap = ws.snapshot()?;
            drop(ws);
            let mut ws = Workspace::open(&project, &shadow)?;
            assert_eq!(ws.snapshot()?, snap);
        }
        #[cfg(windows)]
        Err(Error::Git(err)) if err.message().contains("path too long") => {
            assert!(!shadow.join("info/ievolve-project").exists());
            assert!(Workspace::open(&project, &shadow).is_err());
        }
        Err(err) => return Err(err.into()),
    }
    assert_eq!(fs::read(project.join("test"))?, b"ok");
    Ok(())
}

#[test]
fn opening_a_markerless_shadow_never_reinitializes_it() -> Test {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("project");
    fs::create_dir(&project)?;
    let shadow = tmp.path().join("shadow");
    fs::create_dir_all(shadow.join("info"))?;
    fs::write(shadow.join("HEAD"), b"keep intact")?;
    assert!(Workspace::open(&project, &shadow).is_err());
    assert_eq!(fs::read(shadow.join("HEAD"))?, b"keep intact");
    assert!(!shadow.join("info/ievolve-project").exists());
    assert!(!shadow.join("objects").exists());
    Ok(())
}

#[test]
fn compares_bytes_before_creating_or_replacing_including_same_size_edits() -> Test {
    let tmp = tempfile::tempdir()?;
    let (root, ws) = setup(tmp.path())?;
    let path = Path::new("nested/文档");
    assert!(ws.replace(path, Some(b"missing"), b"bad").is_err());
    assert!(!root.join("nested").exists());
    ws.replace(path, None, b"old\r\n")?;
    assert!(matches!(
        ws.replace(path, None, b"bad"),
        Err(Error::Changed)
    ));
    fs::write(root.join(path), b"new\r\n")?;
    assert!(matches!(
        ws.replace(path, Some(b"old\r\n"), b"bad"),
        Err(Error::Changed)
    ));
    assert_eq!(fs::read(root.join(path))?, b"new\r\n");
    ws.replace(path, Some(b"new\r\n"), b"raw\0\xff")?;
    assert_eq!(fs::read(root.join(path))?, b"raw\0\xff");
    assert_eq!(fs::read_dir(root.join("nested"))?.count(), 1);
    Ok(())
}

#[test]
fn never_follows_links_or_writes_exclusions_and_ignore_rules() -> Test {
    let tmp = tempfile::tempdir()?;
    let (root, ws) = setup(tmp.path())?;
    let outside = tmp.path().join("outside");
    fs::create_dir(&outside)?;
    let file = outside.join("x");
    fs::write(&file, b"old")?;
    fs::hard_link(&file, root.join("hard"))?;
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_dir(&outside, root.join("dir"))?;
        std::os::windows::fs::symlink_file(&file, root.join("link"))?;
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, root.join("dir"))?;
        std::os::unix::fs::symlink(&file, root.join("link"))?;
    }
    for name in ["hard", "link", "dir/x", "../outside/x"] {
        assert!(
            ws.replace(Path::new(name), Some(b"old"), b"bad").is_err(),
            "{name}"
        );
    }
    let rules = fs::read(root.join(".gitignore"))?;
    assert!(
        ws.replace(Path::new(".gitignore"), Some(&rules), b"")
            .is_err()
    );
    for name in [
        "dir/new",
        "src/file.log",
        "ignored/x",
        ".Git/hooks/x",
        ".env.test",
        "src/.Env",
        "nested/.GITIGNORE",
        "GIT~1/HEAD",
        "x:stream",
        "x.",
        "a/../x",
        "NUL.txt",
    ] {
        assert!(ws.replace(Path::new(name), None, b"bad").is_err(), "{name}");
    }
    assert_eq!(fs::read(root.join(".gitignore"))?, rules);
    assert_eq!(fs::read(file)?, b"old");
    assert_eq!(fs::read_dir(&outside)?.count(), 1);
    ws.replace(Path::new("good"), None, b"ok")?;
    #[cfg(windows)]
    assert!(ws.replace(Path::new("GOOD"), Some(b"ok"), b"bad").is_err());
    Ok(())
}

#[test]
fn undo_restores_raw_bytes_and_keeps_created_files_outside_the_project() -> Test {
    let tmp = tempfile::tempdir()?;
    let (root, mut ws) = setup(tmp.path())?;
    fs::write(root.join("code"), b"original\r\n\0\xfe")?;
    fs::write(root.join("other"), b"untouched")?;
    fs::write(root.join("deleted"), b"restore")?;
    let before = ws.snapshot()?;
    ws.replace(Path::new("code"), Some(b"original\r\n\0\xfe"), b"changed")?;
    // Independent changes have the same snapshot semantics as terminal writes.
    fs::create_dir(root.join("src"))?;
    fs::write(root.join("src/created"), b"preserve me\0\xff")?;
    fs::write(root.join("active.log"), b"not tracked")?;
    fs::remove_file(root.join("deleted"))?;
    let after = ws.snapshot()?;
    let untouched = fs::metadata(root.join("other"))?.modified()?;
    drop(ws);
    let shadow = tmp.path().join("shadow");
    let mut ws = Workspace::open(&root, &shadow)?;
    ws.undo(before, after)?;
    assert_eq!(fs::read(root.join("code"))?, b"original\r\n\0\xfe");
    assert_eq!(fs::read(root.join("deleted"))?, b"restore");
    assert_eq!(fs::read(root.join("active.log"))?, b"not tracked");
    assert_eq!(fs::metadata(root.join("other"))?.modified()?, untouched);
    assert!(!root.join("src/created").exists());
    let saved = fs::read_dir(shadow)?
        .filter_map(Result::ok)
        .map(|entry| entry.path().join("src/created"))
        .find(|p| p.is_file())
        .ok_or("created file was not preserved")?;
    assert_eq!(fs::read(saved)?, b"preserve me\0\xff");
    let restored = ws.snapshot()?;
    assert!(ws.same_tree(before, restored)?);
    assert!(!ws.same_tree(after, restored)?);
    Ok(())
}

#[test]
fn undo_refuses_external_changes_and_preflights_all_paths_before_writing() -> Test {
    let tmp = tempfile::tempdir()?;
    let (root, mut ws) = setup(tmp.path())?;
    fs::write(root.join("a"), b"old")?;
    let before = ws.snapshot()?;
    fs::write(root.join("a"), b"new")?;
    let after = ws.snapshot()?;
    fs::write(root.join("other"), b"external")?;
    assert!(matches!(ws.undo(before, after), Err(Error::Changed)));
    assert_eq!(fs::read(root.join("a"))?, b"new");
    assert_eq!(fs::read(root.join("other"))?, b"external");
    fs::create_dir(root.join("z"))?;
    fs::write(root.join("z/.gitignore"), "files\n")?;
    let unsupported = ws.snapshot()?;
    assert!(ws.undo(before, unsupported).is_err());
    assert_eq!(fs::read(root.join("a"))?, b"new");
    assert_eq!(fs::read(root.join("other"))?, b"external");
    assert_eq!(fs::read(root.join("z/.gitignore"))?, b"files\n");
    Ok(())
}

#[cfg(unix)]
#[test]
fn replacement_preserves_permissions_and_undo_restores_executability() -> Test {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir()?;
    let (root, mut ws) = setup(tmp.path())?;
    let file = root.join("run");
    fs::write(&file, b"old")?;
    fs::set_permissions(&file, fs::Permissions::from_mode(0o751))?;
    let before = ws.snapshot()?;
    ws.replace(Path::new("run"), Some(b"old"), b"new")?;
    assert_eq!(fs::metadata(&file)?.permissions().mode() & 0o777, 0o751);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?;
    let after = ws.snapshot()?;
    ws.undo(before, after)?;
    assert_ne!(fs::metadata(&file)?.permissions().mode() & 0o100, 0);
    Ok(())
}
