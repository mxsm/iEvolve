//! Trust only the user's hook settings. Inspect repository entries by metadata only.
use crate::files::{Directory, denied};
use std::{
    fs,
    io::{self, ErrorKind, Read},
    path::{Component, Path},
};

const NAME: &str = "hooks.json";
const LIMIT: u64 = 64 * 1024;

pub fn hook_settings(home: &Path, project: &Path) -> io::Result<(Option<String>, bool)> {
    if !home.is_absolute()
        || home.components().any(|part| part == Component::ParentDir)
        || home.starts_with(project)
        || project.starts_with(home)
    {
        return Err(denied());
    }
    let project = Directory::project(project)?.pin_project()?;
    let repository_hooks = match project.child(".ievolve") {
        Ok(dir) => !matches!(dir.is_dir(NAME), Err(e) if e.kind() == ErrorKind::NotFound),
        Err(e) => e.kind() != ErrorKind::NotFound,
    };

    for ancestor in home.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let meta = match fs::symlink_metadata(ancestor) {
            Ok(meta) => meta,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok((None, repository_hooks)),
            Err(e) => return Err(e),
        };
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
    let root = Directory::project(home)?.pin_project()?;
    if root.path().starts_with(project.path()) || project.path().starts_with(root.path()) {
        return Err(denied());
    }
    let file = match root.file(NAME) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok((None, repository_hooks)),
        Err(e) => return Err(e),
    };
    let mut text = String::new();
    if file.take(LIMIT + 1).read_to_string(&mut text)? as u64 > LIMIT {
        return Err(denied());
    }
    Ok((Some(text), repository_hooks))
}
