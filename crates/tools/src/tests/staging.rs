use super::*;
use std::{cell::RefCell, path::PathBuf};

fn project_files(
    project: &Path,
    include: impl Fn(&Path) -> bool,
) -> Result<Vec<(PathBuf, Vec<u8>)>> {
    Ok(Project::open(project)?.files(include)?)
}

#[test]
fn every_command_rechecks_the_original_project_identity() -> Result {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("project");
    fs::create_dir(&root)?;
    fs::write(root.join("file"), b"first")?;
    let project = Project::open(&root)?;
    assert_eq!(project.files(|_| true)?[0].1, b"first");
    fs::write(root.join("file"), b"next")?;
    assert_eq!(project.files(|_| true)?[0].1, b"next");
    fs::rename(&root, tmp.path().join("moved"))?;
    fs::create_dir(&root)?;
    fs::write(root.join("file"), b"replacement")?;
    assert!(project.files(|_| true).is_err());
    Ok(())
}

#[test]
fn staging_respects_ignore_rules_sensitive_names_and_file_permissions() -> Result {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("project");
    for name in [
        "src",
        "ignored",
        "nested/.git",
        "target",
        ".ssh",
        "private",
        ".aws",
        ".gnupg",
        "node_modules",
    ] {
        fs::create_dir_all(root.join(name))?;
    }
    fs::write(root.join(".gitignore"), "ignored/\n*.log\n")?;
    fs::write(root.join("src/.gitignore"), "!keep.log\n")?;
    // Never descend into excluded directories, even to parse rules.
    for name in [
        "ignored",
        "nested/.git",
        "target",
        ".ssh",
        "private",
        ".aws",
        ".gnupg",
        "node_modules",
    ] {
        fs::write(root.join(name).join(".gitignore"), [0xff])?;
    }
    for name in [
        "src/deny.txt",
        ".ENV.local",
        ".env",
        "src/no.log",
        "src/key.PEM",
        "id_rsa",
        "cert.key",
        "credentials.json",
        "id_ed25519",
    ] {
        fs::write(root.join(name), "blocked")?;
    }
    fs::write(
        root.join("notes.txt"),
        format!("-----BEGIN {} PRIVATE KEY-----\ntest only\n", "OPENSSH"),
    )?;
    fs::write(root.join("draft"), format!("sk-{}", "x".repeat(32)))?;
    fs::write(root.join("binary"), b"a\0b")?;
    fs::write(root.join("invalid"), [0xff])?;
    fs::write(root.join("src/keep.log"), "文档\r\n")?;
    fs::write(root.join("a"), "safe")?;
    let outside = tmp.path().join("external");
    fs::write(&outside, "outside")?;
    symlink_file(&outside, root.join("link"))?;
    fs::hard_link(&outside, root.join("hard"))?;
    symlink_dir(tmp.path(), root.join("loop"))?;
    let seen = RefCell::new(Vec::<PathBuf>::new());
    let files = project_files(&root, |path| {
        assert!(path.is_relative() && path.iter().all(|name| name != ".."));
        seen.borrow_mut().push(path.to_owned());
        path != Path::new("src/deny.txt")
    })?;
    assert_eq!(
        files,
        [
            (".gitignore".into(), b"ignored/\n*.log\n".to_vec()),
            ("a".into(), b"safe".to_vec()),
            ("src/.gitignore".into(), b"!keep.log\n".to_vec()),
            ("src/keep.log".into(), "文档\r\n".as_bytes().to_vec()),
        ]
    );
    assert_eq!(
        files,
        project_files(&root, |p| p != Path::new("src/deny.txt"))?
    );
    for name in [
        ".env",
        ".ENV.local",
        "src/no.log",
        "id_rsa",
        "cert.key",
        "credentials.json",
        "src/key.PEM",
        "id_ed25519",
    ] {
        assert!(!seen.borrow().contains(&PathBuf::from(name)), "{name}");
    }
    Ok(())
}

#[test]
fn a_private_root_or_a_depth_limit_is_not_a_partial_snapshot() -> Result {
    let tmp = tempfile::tempdir()?;
    let nested = tmp.path().join(".ssh/sub");
    fs::create_dir_all(&nested)?;
    fs::write(nested.join("example"), "not for a command")?;
    assert!(project_files(&nested, |_| true).is_err());
    fs::write(tmp.path().join("a"), "ok")?;
    let mut deep = tmp.path().to_owned();
    for _ in 0..scan::MAX_DEPTH {
        deep.push("d");
    }
    fs::create_dir_all(deep)?;
    assert!(project_files(tmp.path(), |_| true).is_err());
    Ok(())
}

#[test]
fn unsafe_or_disallowed_rules_never_produce_a_partial_snapshot() -> Result {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("project");
    fs::create_dir(&root)?;
    fs::write(root.join("public"), "ok")?;
    let outside = tmp.path().join("external");
    fs::write(&outside, "*\n")?;
    let rules = root.join(".gitignore");
    fs::write(&rules, "*.log\n")?;
    assert!(project_files(&root, |p| p != Path::new(".gitignore")).is_err());
    fs::write(&rules, "x\n".repeat(2049))?;
    assert!(project_files(&root, |_| true).is_err());
    fs::write(&rules, [0xff])?;
    assert!(project_files(&root, |_| true).is_err());
    fs::remove_file(&rules)?;
    symlink_file(&outside, &rules)?;
    assert!(project_files(&root, |_| true).is_err());
    fs::remove_file(&rules)?;
    fs::hard_link(&outside, &rules)?;
    assert!(project_files(&root, |_| true).is_err());
    Ok(())
}

#[test]
fn completion_lists_files_without_ignored_or_private_ones() -> Result {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("project");
    fs::create_dir_all(root.join("src/deep"))?;
    fs::create_dir_all(root.join("ignored"))?;
    fs::create_dir_all(root.join("broken"))?;
    fs::write(root.join(".gitignore"), "ignored/\n*.log\n")?;
    // The rules of this folder cannot be read, so none of its files show up.
    fs::write(root.join("broken/.gitignore"), [0xff, 0xfe, 0])?;
    fs::write(dir.path().join("outside.txt"), "x")?;
    for name in [
        "a.log",
        ".env",
        "ignored/b.txt",
        "broken/c.txt",
        "src/deep/购物车.js",
        "src/my file.js",
        "screen.png",
        "z.txt",
    ] {
        fs::write(root.join(name), "x")?;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.path().join("outside.txt"), root.join("link.txt"))?;
    assert_eq!(
        crate::project_files(&root)?,
        [
            ".gitignore",
            "screen.png",
            "src/deep/购物车.js",
            "src/my file.js",
            "z.txt"
        ]
    );
    Ok(())
}

#[test]
fn preflight_counts_build_filters_and_refuses_incomplete_input() -> Result {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    for build in ["target", "NODE_MODULES"] {
        fs::create_dir(root.join(build))?;
        fs::write(root.join(build).join(".gitignore"), [0xff])?;
    }
    fs::write(root.join("a"), "small")?;
    fs::write(root.join("z"), vec![b'x'; scan::MAX_FILE])?;
    let project = Project::open(root)?;
    let mut stats = scan::ScanStats::default();
    assert_eq!(project.measured_files(|_| true, &mut stats)?.len(), 2);
    assert_eq!(stats.entries, 4);
    assert_eq!((stats.build_entries, stats.filtered), (2, 2));
    assert_eq!(stats.blocked_by, None);
    fs::write(root.join("z"), vec![b'x'; scan::MAX_FILE + 1])?;
    assert!(project.measured_files(|_| true, &mut stats).is_err());
    assert_eq!(stats.blocked_by, Some("file_bytes"));
    assert_eq!(stats.largest_file_bytes, scan::MAX_FILE as u64 + 1);
    assert!(project.files(|_| true).is_err());
    fs::write(root.join(".gitignore"), vec![b'x'; 65537])?;
    assert!(project.measured_files(|_| true, &mut stats).is_err());
    assert_eq!(stats.blocked_by, Some("rules_bytes"));
    Ok(())
}
