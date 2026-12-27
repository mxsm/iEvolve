//! Read only the documented pack files through pinned directories.
use crate::{
    files::{Directory, denied},
    scan, staging,
};
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub skill: String,
    pub policy: String,
    pub checks: String,
    pub cases: Vec<String>,
}

pub(crate) fn names(dir: &Directory, limit: usize) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for name in dir.names()? {
        let name = name?;
        if matches!(name.as_str(), "." | "..") {
            continue;
        }
        if names.len() >= limit || !scan::allowed_name(&name) || staging::excluded(&name) {
            return Err(denied());
        }
        names.push(name);
    }
    names.sort_unstable();
    Ok(names)
}

fn text(dir: &Directory, name: &str) -> io::Result<String> {
    const MAX: u64 = 64 * 1024;
    if dir.is_dir(name)? {
        return Err(denied());
    }
    let file = dir.file(name)?;
    if file.metadata()?.len() > MAX {
        return Err(denied());
    }
    let mut value = String::new();
    if file.take(MAX + 1).read_to_string(&mut value)? as u64 > MAX
        || value.contains('\0')
        || staging::sensitive(&value)
    {
        return Err(denied());
    }
    Ok(value)
}

pub(crate) fn pinned_source(folder: &Path) -> io::Result<Directory> {
    let folder = std::path::absolute(folder)?;
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(folder.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        {
            return Err(denied());
        }
    }
    // Validate from the filesystem root before resolving any child components.
    for ancestor in folder.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let meta = fs::symlink_metadata(ancestor)?;
        if !meta.is_dir() {
            return Err(denied());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(denied());
            }
        }
    }
    Directory::project(&folder)?.pin_project()
}

pub fn read(folder: &Path) -> io::Result<Source> {
    let root = pinned_source(folder)?;
    if names(&root, 4)? != ["SKILL.md", "cases", "checks.toml", "policy.toml"]
        || !root.is_dir("cases")?
    {
        return Err(denied());
    }
    let dir = root.child("cases")?;
    let files = names(&dir, 32)?;
    if files.is_empty() || files.iter().any(|f| !f.ends_with(".toml") || f == ".toml") {
        return Err(denied());
    }
    Ok(Source {
        skill: text(&root, "SKILL.md")?,
        policy: text(&root, "policy.toml")?,
        checks: text(&root, "checks.toml")?,
        cases: files
            .iter()
            .map(|f| text(&dir, f))
            .collect::<io::Result<_>>()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::{symlink as symlink_dir, symlink as symlink_file};
    #[cfg(windows)]
    use std::os::windows::fs::{symlink_dir, symlink_file};

    fn fixture() -> io::Result<tempfile::TempDir> {
        let temp = tempfile::tempdir()?;
        layout(temp.path())?;
        Ok(temp)
    }
    fn layout(root: &Path) -> io::Result<()> {
        fs::create_dir_all(root.join("cases"))?;
        for file in ["SKILL.md", "policy.toml", "checks.toml", "cases/b.toml"] {
            fs::write(root.join(file), file)?;
        }
        Ok(())
    }

    #[test]
    fn source_order_and_limits_are_deterministic() -> io::Result<()> {
        let tmp = fixture()?;
        let root = tmp.path();
        fs::write(root.join("cases/a.toml"), "first")?;
        fs::write(root.join("SKILL.md"), vec![b'x'; 65536])?;
        let source = read(root)?;
        assert_eq!(source.skill.len(), 65536);
        assert_eq!(source.policy, "policy.toml");
        assert_eq!(source.checks, "checks.toml");
        assert_eq!(source.cases, ["first", "cases/b.toml"]);
        for n in 0..30 {
            fs::write(root.join(format!("cases/{n}.toml")), "example")?;
        }
        assert_eq!(read(root)?.cases.len(), 32);
        fs::write(root.join("cases/extra.toml"), "example")?;
        assert!(read(root).is_err());
        Ok(())
    }

    #[test]
    fn reject_unknown_files_nested_directories_invalid_text_and_oversize() -> io::Result<()> {
        for name in ["other", "SKILL.md.bak", "cases/a.sh", "cases/.toml"] {
            let tmp = fixture()?;
            fs::write(tmp.path().join(name), "ignored")?;
            assert!(read(tmp.path()).is_err(), "{name}");
        }
        let tmp = fixture()?;
        fs::create_dir(tmp.path().join("cases/nested.toml"))?;
        assert!(read(tmp.path()).is_err());
        for file in ["SKILL.md", "policy.toml", "checks.toml", "cases/b.toml"] {
            let tmp = fixture()?;
            for bytes in [vec![0xff], vec![0], vec![b'x'; 65537]] {
                fs::write(tmp.path().join(file), bytes)?;
                assert!(read(tmp.path()).is_err(), "{file}");
            }
        }
        Ok(())
    }

    #[test]
    fn links_are_refused_including_directory_ancestors() -> io::Result<()> {
        let tmp = fixture()?;
        let outside = tempfile::tempdir()?;
        let root = tmp.path();
        let alias = outside.path().join("alias");
        let parent = outside.path().join("parent");
        layout(&parent.join("pack"))?;
        symlink_dir(&parent, &alias)?;
        assert!(read(&alias.join("pack")).is_err());
        let case = root.join("cases/a.toml");
        let source = outside.path().join("sample");
        fs::write(&source, "other")?;
        fs::hard_link(&source, &case)?;
        assert!(read(root).is_err());
        fs::remove_file(&case)?;
        symlink_file(&source, &case)?;
        assert!(read(root).is_err());
        let moved = outside.path().join("real");
        fs::rename(root.join("cases"), &moved)?;
        fs::remove_file(moved.join("a.toml"))?;
        symlink_dir(&moved, root.join("cases"))?;
        assert!(read(root).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn sockets_are_not_case_files() -> io::Result<()> {
        let tmp = fixture()?;
        let _socket = std::os::unix::net::UnixListener::bind(tmp.path().join("cases/socket.toml"))?;
        assert!(read(tmp.path()).is_err());
        Ok(())
    }
}
