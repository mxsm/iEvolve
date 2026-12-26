use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
};

use crate::is_link;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unsafe workspace entry")
}

fn invalid_character(c: char) -> bool {
    c.is_control()
        || r#"\/:*?"<>|"#.contains(c)
        || matches!(
            c,
            '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
                | '\u{206a}'..='\u{206f}' | '\u{feff}'
        )
}

// Use one portable name policy for both local entries and untrusted tree paths.
// Reject stream syntax, Win32 normalization, DOS devices and short aliases.
fn included_name(name: &str) -> io::Result<bool> {
    if name.is_empty() || name.ends_with([' ', '.']) || name.chars().any(invalid_character) {
        return Err(invalid());
    }
    let upper = name.to_uppercase();
    if matches!(upper.as_str(), ".GIT" | ".ENV") || upper.starts_with(".ENV.") {
        return Ok(false);
    }
    let stem = upper
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    if matches!(stem, "CON" | "PRN" | "NUL" | "AUX" | "CONIN$" | "CONOUT$")
        || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|n| {
                matches!(
                    n,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        || stem
            .rsplit_once('~')
            .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(invalid());
    }
    Ok(true)
}

pub(crate) fn valid_path(relative: &Path) -> bool {
    relative.to_str().is_some_and(|s| {
        s.split(std::path::is_separator)
            .all(|name| matches!(included_name(name), Ok(true)))
    })
}

fn executable(meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o100 != 0
    }
    #[cfg(windows)]
    {
        let _ = meta;
        false
    }
}

fn add_rules(dir: &Path, rules: &mut Vec<Gitignore>) -> io::Result<()> {
    let metadata = fs::symlink_metadata(dir)?;
    if !metadata.is_dir() || is_link(&metadata) {
        return Err(invalid());
    }
    let path = dir.join(".gitignore");
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && !is_link(&meta) => {}
        Ok(_) => return Err(invalid()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    }
    // GitignoreBuilder::add would reopen a path. Parse only the checked
    // handle, without consulting a repository, global Git config or .ignore.
    let file = crate::open_file(&path)?;
    let mut builder = GitignoreBuilder::new(dir);
    builder
        .case_insensitive(cfg!(windows))
        .map_err(io::Error::other)?;
    for (i, line) in BufReader::new(file).lines().enumerate() {
        let line = line?;
        if line.contains('\0') {
            return Err(invalid());
        }
        let pattern = if i == 0 {
            line.trim_start_matches('\u{feff}')
        } else {
            &line
        };
        builder.add_line(None, pattern).map_err(io::Error::other)?;
    }
    rules.push(builder.build().map_err(io::Error::other)?);
    Ok(())
}

fn matches_rules(rules: &[Gitignore], path: &Path, is_dir: bool) -> bool {
    // Last match wins within a file. A nearer .gitignore takes precedence
    // over all ancestors, including when it explicitly re-includes a file.
    rules
        .iter()
        .rev()
        .map(|rule| rule.matched(path, is_dir))
        .find(|m| !m.is_none())
        .is_some_and(|m| m.is_ignore())
}

pub(crate) fn scan(root: &Path) -> io::Result<BTreeMap<PathBuf, bool>> {
    let mut files = BTreeMap::new();
    let mut rules = Vec::new();
    // Iterative depth-first traversal keeps only one active matcher stack.
    let mut pending = vec![(root.to_owned(), 0)];
    while let Some((dir, depth)) = pending.pop() {
        rules.truncate(depth);
        add_rules(&dir, &mut rules)?;
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_str().ok_or_else(invalid)?;
            if !included_name(name)? {
                continue;
            }
            let path = entry.path();
            let metadata = entry.metadata()?;
            if matches_rules(&rules, &path, metadata.is_dir()) {
                continue;
            }
            if is_link(&metadata) {
                return Err(invalid());
            }
            if metadata.is_dir() {
                pending.push((path, rules.len()));
            } else if metadata.is_file() {
                let relative = path.strip_prefix(root).map_err(|_| invalid())?;
                files.insert(relative.to_owned(), executable(&metadata));
            } else {
                return Err(invalid());
            }
        }
    }
    Ok(files)
}

/// Re-evaluate each ancestor before descending. An excluded parent cannot be
/// re-included by a pattern below it. Missing directories may be recreated.
pub(crate) fn ignored(root: &Path, relative: &Path) -> io::Result<bool> {
    if !valid_path(relative) {
        return Err(invalid());
    }
    let mut current = root.to_owned();
    let mut parts = relative.iter().peekable();
    let mut rules = Vec::new();
    let mut missing = false;
    while let Some(name) = parts.next() {
        if !missing {
            add_rules(&current, &mut rules)?;
        }
        current.push(name);
        let is_dir = parts.peek().is_some();
        if matches_rules(&rules, &current, is_dir) {
            return Ok(true);
        }
        if !missing {
            match fs::symlink_metadata(&current) {
                Ok(meta) if is_link(&meta) => return Err(invalid()),
                Ok(meta) if is_dir && meta.is_dir() => {}
                Ok(meta) if !is_dir && meta.is_file() => {}
                Ok(_) => return Err(invalid()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => missing = true,
                Err(e) => return Err(e),
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn only_local_gitignore_rules_apply_with_nested_overrides() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        for dir in ["src", "cache", "src/.Git", " .notes", ".git/info"] {
            fs::create_dir_all(root.join(dir))?;
        }
        fs::write(
            root.join(".gitignore"),
            "\u{feff}*.log\r\n/local\ncache/\n!cache/keep\n",
        )?;
        fs::write(root.join("src/.gitignore"), "!keep.log\n/local-only\n")?;
        fs::write(root.join(".ignore"), "tracked\n")?;
        fs::write(root.join(".git/info/exclude"), "tracked\n")?;
        for dir in ["cache", ".git", "src/.Git"] {
            fs::write(root.join(dir).join(".gitignore"), [0xff])?;
        }
        for name in [
            "tracked",
            "local",
            "src/local",
            "src/local-only",
            "cache/keep",
            "loss.log",
            "src/keep.log",
            "src/loss.log",
            "src/.env",
            "src/.ENV.dev",
            ".env.example",
            ".envrc",
            " .notes/文档",
        ] {
            fs::write(root.join(name), b"fixture")?;
        }
        let files = scan(root)?;
        let expected = [
            ".gitignore",
            "src/.gitignore",
            ".ignore",
            "tracked",
            "src/local",
            "src/keep.log",
            ".envrc",
            " .notes/文档",
        ];
        assert_eq!(
            files,
            expected
                .into_iter()
                .map(|name| (PathBuf::from(name), false))
                .collect()
        );
        for name in expected {
            assert!(!ignored(root, Path::new(name))?, "{name}");
        }
        for name in [
            "local",
            "src/local-only",
            "cache/keep",
            "loss.log",
            "new/deep/loss.log",
            "src/loss.log",
        ] {
            assert!(ignored(root, Path::new(name))?, "{name}");
        }
        // Restore must use the current rules, even for a deleted file.
        fs::write(root.join("src/.gitignore"), "/local\n/removed\n")?;
        assert!(ignored(root, Path::new("src/local"))?);
        assert!(ignored(root, Path::new("src/removed"))?);
        Ok(())
    }

    #[test]
    fn rejects_aliases_and_reserved_components_in_external_paths() {
        for name in [
            "",
            ".",
            "..",
            "/outside",
            "C:relative",
            r"\\host\share\file",
            "../outside",
            "src/../outside",
            r"src\..\outside",
            "file:stream",
            "dir/.git",
            ".GIT/hooks/x",
            ".git./config",
            "GIT~1/config",
            "src/.env",
            "src/.EnV.test",
            "NUL.txt",
            "COM¹",
            "other/LPT2.log",
            "src/file ",
            "a\u{1b}b",
            "src//sub",
            "dir/./file",
        ] {
            assert!(!valid_path(Path::new(name)), "{name:?}");
        }
        for name in [
            "src/文档",
            "src/main.rs",
            ".gitconfig",
            ".gitignore",
            ".envrc",
            "a b",
        ] {
            assert!(valid_path(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn fails_closed_on_linked_files_directories_and_ignore_rules() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("project");
        let outside = tmp.path().join("outside");
        fs::create_dir(&root)?;
        fs::create_dir(&outside)?;
        fs::write(outside.join("rules"), "*\n")?;
        fs::hard_link(outside.join("rules"), root.join(".gitignore"))?;
        assert!(scan(&root).is_err());
        assert!(ignored(&root, Path::new("file")).is_err());
        fs::remove_file(root.join(".gitignore"))?;
        #[cfg(windows)]
        std::os::windows::fs::symlink_file(outside.join("rules"), root.join(".gitignore"))?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.join("rules"), root.join(".gitignore"))?;
        assert!(scan(&root).is_err());
        assert!(ignored(&root, Path::new("file")).is_err());
        fs::remove_file(root.join(".gitignore"))?;
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&outside, root.join("link"))?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join("link"))?;
        assert!(scan(&root).is_err());
        assert!(ignored(&root, Path::new("link/file")).is_err());
        Ok(())
    }

    #[test]
    fn malformed_ignore_file_cannot_silently_include_files() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        fs::write(root.join(".gitignore"), [0xff])?;
        assert!(scan(root).is_err());
        assert!(ignored(root, Path::new("file")).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn records_git_executable_bit() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir()?;
        let file = tmp.path().join("run");
        fs::write(&file, b"")?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o700))?;
        assert_eq!(scan(tmp.path())?.get(Path::new("run")), Some(&true));
        Ok(())
    }
}
