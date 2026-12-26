use std::{
    collections::BTreeMap,
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use ievolve_workspace::{Change, ChangeKind, Workspace};

type Test = Result<(), Box<dyn std::error::Error>>;
const TEXT: &[u8] = b"line one\r\nline two\n$Id: preserve this $\r\nno newline";
const EDIT: &str = "IEVOLVE_ROUNDTRIP_FIXTURE";

fn project(root: &Path) -> io::Result<PathBuf> {
    let dir = root.join("project with spaces");
    fs::create_dir_all(dir.join("src"))?;
    fs::write(dir.join(".gitignore"), "ignored.*\n")?;
    fs::write(dir.join("src/.gitignore"), "/cache.bin\n")?;
    fs::write(dir.join("ignored.txt"), "excluded")?;
    fs::write(dir.join("src/cache.bin"), "local")?;
    fs::write(dir.join("src/mixed.txt"), TEXT)?;
    fs::write(dir.join("data.bin"), (0..=255u8).collect::<Vec<_>>())?;
    fs::write(dir.join("removed.txt"), "restore this")?;
    fs::write(
        dir.join(".gitattributes"),
        "*.txt text eol=lf ident filter=probe working-tree-encoding=UTF-16LE\n*.bin text filter=probe\n",
    )?;
    Ok(dir)
}

// Construct all repository metadata as fixture bytes. Never ask Git to open
// the user's repository or discover a repository from the copy's directory.
fn install_traps(dir: &Path, marker: &Path) -> io::Result<()> {
    let git = dir.join(".git");
    fs::create_dir_all(git.join("objects/info"))?;
    fs::create_dir_all(git.join("refs/heads"))?;
    fs::create_dir_all(git.join("hooks"))?;
    if !git.join("HEAD").try_exists()? {
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n")?;
        fs::create_dir_all(git.join("info"))?;
        fs::write(git.join("info/exclude"), "# fixture-only exclusions\n")?;
    }
    // Git runs these values as shell commands. Each marker stays inside the
    // temporary fixture, even when the command runs with a different cwd.
    let target = marker
        .to_string_lossy()
        .replace('\\', "/")
        .replace('\'', "'\\''");
    let command = format!("echo called > '{target}'");
    fs::write(
        git.join("config"),
        format!(
            "[core]\n\tbare = false\n\tautocrlf = true\n\tfsmonitor = {command:?}\n\
             [filter \"probe\"]\n\tclean = {command:?}\n\tsmudge = {command:?}\n\trequired = true\n"
        ),
    )?;
    fs::write(git.join("hooks/pre-commit"), "#!/bin/sh\nexit 1\n")
}

type Tree = BTreeMap<PathBuf, Option<Vec<u8>>>;

fn metadata_tree(root: &Path) -> io::Result<Tree> {
    let mut files = Tree::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        for entry in fs::read_dir(root.join(&relative))? {
            let entry = entry?;
            let path = relative.join(entry.file_name());
            let kind = entry.file_type()?;
            if kind.is_dir() {
                files.insert(path.clone(), None);
                pending.push(path);
            } else {
                assert!(kind.is_file());
                files.insert(path, Some(fs::read(entry.path())?));
            }
        }
    }
    Ok(files)
}

fn changed(changes: Vec<Change>) -> BTreeMap<PathBuf, ChangeKind> {
    changes.into_iter().map(|c| (c.path, c.kind)).collect()
}

#[test]
fn restore_after_external_edits() -> Test {
    // Reuse the test executable as a shell-free, finite external command.
    if let Some(root) = env::var_os(EDIT) {
        assert!(env::current_dir()?.canonicalize()? == fs::canonicalize(root)?);
        assert_eq!(fs::read("src/mixed.txt")?, TEXT);
        fs::write("src/mixed.txt", "changed by a process")?;
        fs::write("data.bin", [255, 0, 127])?;
        fs::write("created.txt", "new work")?;
        fs::write("ignored.txt", "new excluded data")?;
        fs::write("src/cache.bin", "new cache")?;
        fs::remove_file("removed.txt")?;
        return Ok(());
    }
    for with_git in [false, true] {
        let temp = tempfile::tempdir()?;
        let dir = project(temp.path())?;
        let marker = temp.path().join("user-config-ran");
        let git = dir.join(".git");
        let original = if with_git {
            install_traps(&dir, &marker)?;
            Some(metadata_tree(&git)?)
        } else {
            None
        };
        let shadow = temp.path().join("shadow.git");
        let mut ws = Workspace::open(&dir, &shadow)?;
        let a = ws.snapshot()?;
        assert_eq!(
            fs::read_to_string(shadow.join("info/attributes"))?.trim(),
            "* -text -filter -ident -working-tree-encoding"
        );
        let mut command = Command::new(env::current_exe()?);
        command.current_dir(&dir).env_clear().env(EDIT, &dir);
        #[cfg(windows)]
        command.env(
            "SystemRoot",
            env::var_os("SystemRoot").ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?,
        );
        let output = command
            .args(["--exact", "restore_after_external_edits"])
            .output()?;
        assert!(output.status.success());
        let b = ws.snapshot()?;
        assert_eq!(
            changed(ws.diff(a, b)?),
            BTreeMap::from([
                ("src/mixed.txt".into(), ChangeKind::Modified),
                ("data.bin".into(), ChangeKind::Modified),
                ("created.txt".into(), ChangeKind::Added),
                ("removed.txt".into(), ChangeKind::Deleted),
            ])
        );
        drop(ws);
        let ws = Workspace::open(&dir, &shadow)?;
        for name in ["src/mixed.txt", "data.bin", "removed.txt"] {
            ws.restore_file(a, Path::new(name))?;
        }
        assert_eq!(fs::read(dir.join("src/mixed.txt"))?, TEXT);
        assert_eq!(
            fs::read(dir.join("data.bin"))?,
            (0..=255u8).collect::<Vec<_>>()
        );
        assert_eq!(fs::read(dir.join("removed.txt"))?, b"restore this");
        for (name, expected) in [
            ("ignored.txt", "new excluded data"),
            ("src/cache.bin", "new cache"),
            ("created.txt", "new work"),
        ] {
            assert!(ws.restore_file(a, Path::new(name)).is_err());
            assert_eq!(fs::read_to_string(dir.join(name))?, expected);
        }
        drop(ws);
        assert!(!marker.try_exists()?);
        if let Some(original) = original {
            assert_eq!(metadata_tree(&git)?, original);
        } else {
            assert!(!git.try_exists()?);
        }
    }
    Ok(())
}

#[test]
fn reads_copy_changes_without_loading_its_git_configuration() -> Test {
    let temp = tempfile::tempdir()?;
    let dir = project(temp.path())?;
    let original_marker = temp.path().join("original-config-ran");
    let copy_marker = temp.path().join("copy-config-ran");
    install_traps(&dir, &original_marker)?;
    let original = metadata_tree(&dir.join(".git"))?;
    let mut ws = Workspace::open(&dir, &temp.path().join("shadow.git"))?;
    let a = ws.snapshot()?;
    let dest = temp.path().join("independent copy");
    ws.copy(a, &dest)?;
    assert_eq!(fs::read(dest.join("src/mixed.txt"))?, TEXT);
    assert_eq!(
        fs::read(dest.join("data.bin"))?,
        fs::read(dir.join("data.bin"))?
    );
    for excluded in [
        "ignored.txt",
        "src/cache.bin",
        ".git/hooks/pre-commit",
        ".git/objects/info/alternates",
    ] {
        assert!(!dest.join(excluded).try_exists()?);
    }
    assert!(dest.join(".git/HEAD").is_file());
    let config = fs::read_to_string(dest.join(".git/config"))?;
    assert!(!config.contains("fsmonitor") && !config.contains("probe"));
    install_traps(&dest, &copy_marker)?;
    let copy = metadata_tree(&dest.join(".git"))?;
    let clean = ws.snapshot_from(&dest)?;
    assert!(ws.diff(a, clean)?.is_empty());
    fs::write(dest.join("src/mixed.txt"), "changed in copy")?;
    fs::write(dest.join("ignored.txt"), "excluded")?;
    let b = ws.snapshot_from(&dest)?;
    assert_eq!(
        changed(ws.diff(a, b)?),
        BTreeMap::from([("src/mixed.txt".into(), ChangeKind::Modified)])
    );
    assert_eq!(fs::read(dir.join("src/mixed.txt"))?, TEXT);
    drop(ws);
    assert!(!original_marker.try_exists()?);
    assert!(!copy_marker.try_exists()?);
    assert_eq!(metadata_tree(&dir.join(".git"))?, original);
    assert_eq!(metadata_tree(&dest.join(".git"))?, copy);
    Ok(())
}
