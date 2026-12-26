use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::{Component, Path, PathBuf},
};

/// A project-relative comparison key, never a path to open. The filesystem
/// operation still needs confinement at execution time in case a path changes.
pub(super) fn normalize(root: &Path, path: &Path) -> Option<PathBuf> {
    if path.as_os_str().is_empty() || root.canonicalize().ok()? != root || !root.is_dir() {
        return None;
    }
    let mut current = root.to_owned();
    let mut key = PathBuf::new();
    let mut parts = relative(root, path)?.components().peekable();
    let mut missing = false;
    while let Some(part) = parts.next() {
        let name = match part {
            Component::CurDir => continue,
            Component::Normal(name) => name,
            _ => return None,
        };
        let normalized = component(name)?;
        key.push(&normalized);
        if missing {
            continue;
        }
        let next = current.join(name);
        let metadata = match fs::symlink_metadata(&next) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                missing = true;
                continue;
            }
            Err(_) => return None,
        };
        if is_link(&metadata)
            || !(metadata.is_dir()
                || (parts.peek().is_none() && metadata.is_file() && single_link(&next, &metadata)?))
        {
            return None;
        }
        // In particular, an 8.3 alias can resolve to a different long name.
        let actual = next.canonicalize().ok()?;
        if actual.parent()? != current || component(actual.file_name()?)? != normalized {
            return None;
        }
        current = actual;
    }
    Some(key)
}

#[cfg(unix)]
fn relative<'a>(root: &Path, path: &'a Path) -> Option<&'a Path> {
    if path.is_absolute() {
        path.strip_prefix(root).ok()
    } else {
        Some(path)
    }
}

#[cfg(windows)]
fn relative<'a>(root: &Path, path: &'a Path) -> Option<&'a Path> {
    use std::path::Prefix;
    fn drive(prefix: Component<'_>) -> Option<u8> {
        let Component::Prefix(prefix) = prefix else {
            return None;
        };
        match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => Some(letter),
            _ => None,
        }
    }
    // canonicalize returns a verbatim disk path. Also accept a regular
    // absolute disk path, without accepting device namespaces or UNC paths.
    let mut base = root.components();
    let disk = drive(base.next()?)?;
    if !path.is_absolute() {
        return Some(path);
    }
    let mut parts = path.components();
    if disk != drive(parts.next()?)? || !base.all(|c| parts.next() == Some(c)) {
        return None;
    }
    Some(parts.as_path())
}

#[cfg(unix)]
fn component(name: &OsStr) -> Option<OsString> {
    (!name.as_encoded_bytes().contains(&0)).then(|| name.to_owned())
}

#[cfg(windows)]
fn component(name: &OsStr) -> Option<OsString> {
    let name = name.to_str()?;
    if name.ends_with([' ', '.'])
        || name
            .chars()
            .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c) || c.to_uppercase().count() != 1)
    {
        return None;
    }
    let key = name.to_uppercase();
    let stem = key.split('.').next()?.trim_end_matches(' ');
    if matches!(stem, "CON" | "CONIN$" | "CONOUT$" | "PRN" | "AUX" | "NUL")
        || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|s| {
                matches!(
                    s,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        || stem
            .rsplit_once('~')
            .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some(key.into())
}

#[cfg(unix)]
fn is_link(metadata: &fs::Metadata) -> bool {
    metadata.is_symlink()
}

#[cfg(windows)]
fn is_link(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(unix)]
fn single_link(_path: &Path, metadata: &fs::Metadata) -> Option<bool> {
    use std::os::unix::fs::MetadataExt;
    Some(metadata.nlink() == 1)
}

#[cfg(windows)]
fn single_link(path: &Path, _metadata: &fs::Metadata) -> Option<bool> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let file = fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let info = winapi_util::file::information(&file).ok()?;
    Some(info.number_of_links() == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io};

    #[test]
    fn scopes_refer_to_the_project_and_may_include_new_paths() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        // The temporary directory itself can be a Windows short name such as
        // RUNNER~1, which is refused on purpose. Drop only the \\?\ prefix.
        let text = root.to_str().ok_or(io::ErrorKind::InvalidData)?;
        let plain = Path::new(text.strip_prefix(r"\\?\").unwrap_or(text));
        fs::create_dir(root.join("部署"))?;
        fs::write(root.join("部署/数据"), "fixture")?;
        for path in [Path::new("."), &root, plain] {
            assert_eq!(normalize(&root, path), Some(PathBuf::new()));
        }
        for name in ["部署/数据", "部署/新目录/文件"] {
            for path in [
                PathBuf::from(".").join(name),
                root.join(name),
                plain.join(name),
            ] {
                assert_eq!(normalize(&root, &path), Some(PathBuf::from(name)));
            }
        }
        Ok(())
    }

    #[test]
    fn rejects_traversal_outside_paths_and_file_ancestors() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("project");
        fs::create_dir(&root)?;
        let root = root.canonicalize()?;
        fs::write(root.join("plain"), b"")?;
        // PathBuf::join on Windows verbatim paths would erase the '..'.
        let mut traversal = root.clone().into_os_string();
        for name in ["..", "project", "deploy"] {
            traversal.push(std::path::MAIN_SEPARATOR_STR);
            traversal.push(name);
        }
        for path in [
            PathBuf::new(),
            "../project/deploy".into(),
            "new/../deploy".into(),
            "plain/file".into(),
            traversal.into(),
            tmp.path().join("project2/file"),
        ] {
            assert_eq!(normalize(&root, &path), None, "{path:?}");
        }
        Ok(())
    }

    #[test]
    fn rejects_hard_links_and_directory_aliases_even_within_the_project() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        fs::create_dir(root.join("deploy"))?;
        fs::write(root.join("deploy/file"), "fixture")?;
        fs::hard_link(root.join("deploy/file"), root.join("alias"))?;
        #[cfg(unix)]
        std::os::unix::fs::symlink("deploy", root.join("link"))?;
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir("deploy", root.join("link"))?;
        assert!(root.join("link/file").is_file());
        for path in ["alias", "deploy/file", "link", "link/new"] {
            assert_eq!(normalize(&root, Path::new(path)), None, "{path}");
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn refuses_junctions_for_nonexistent_files() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        fs::create_dir(tmp.path().join("deploy"))?;
        let output = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J", "alias", "deploy"])
            .current_dir(tmp.path())
            .output()?;
        assert!(output.status.success());
        assert!(tmp.path().join("alias").is_dir());
        let root = tmp.path().canonicalize()?;
        assert_eq!(normalize(&root, Path::new("alias/new")), None);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn folds_case_on_windows_and_rejects_ambiguous_names() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        fs::create_dir(root.join("Deploy"))?;
        assert_eq!(
            normalize(&root, Path::new("DEPLOY/New")),
            Some("DEPLOY/NEW".into())
        );
        assert_eq!(
            normalize(&root, Path::new("deploy/new")),
            Some("DEPLOY/NEW".into())
        );
        for path in [
            r"\\.\C:\deploy",
            r"\\?\GLOBALROOT\Device",
            r"\\server\share",
            r"\deploy",
            "C:deploy",
            "deploy:stream",
            "deploy./test",
            "deploy /file",
            "deploy/.. /file",
            "con",
            "AUX.txt",
            "COM9",
            "lpt².log",
            "conout$",
            "PRN .txt",
            "nul",
            "d*",
            "depl~1/file",
        ] {
            assert_eq!(normalize(&root, Path::new(path)), None, "{path}");
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn preserves_case_on_unix_and_rejects_dangling_links() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        std::os::unix::fs::symlink("missing", root.join("link"))?;
        assert_eq!(normalize(&root, Path::new("link")), None);
        assert_eq!(normalize(&root, Path::new("Deploy")), Some("Deploy".into()));
        Ok(())
    }
}
