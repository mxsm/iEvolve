use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use crate::{Error, Result, Workspace, is_link, open_file};

pub(super) fn private_dir(parent: &Path) -> io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("undo-").rand_bytes(16);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    builder.tempdir_in(parent)
}

#[cfg(windows)]
fn directory(path: &Path, share: u32) -> Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(share)
        .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_dir() || is_link(&meta) || path.canonicalize()?.as_os_str() != path.as_os_str() {
        return Err(Error::Invalid);
    }
    Ok(file)
}

pub(crate) fn open_root(path: &Path) -> Result<File> {
    #[cfg(windows)]
    {
        directory(path, 1 | 2 | 4)
    }
    #[cfg(unix)]
    {
        use rustix::fs::{Mode, OFlags, open};
        let flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY;
        Ok(open(path, flags, Mode::empty())
            .map_err(io::Error::from)?
            .into())
    }
}

fn same_file(a: &File, b: &File) -> io::Result<bool> {
    #[cfg(windows)]
    {
        use winapi_util::file::information;
        let a = information(a)?;
        let b = information(b)?;
        Ok(
            a.volume_serial_number() == b.volume_serial_number()
                && a.file_index() == b.file_index(),
        )
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let a = a.metadata()?;
        let b = b.metadata()?;
        Ok(a.dev() == b.dev() && a.ino() == b.ino())
    }
}

impl Workspace {
    pub(crate) fn check_root(&self) -> Result<()> {
        if !same_file(&self.identity, &open_root(&self.project)?)? {
            return Err(Error::Changed);
        }
        Ok(())
    }
}

pub(super) struct Target {
    path: PathBuf,
    original: PathBuf,
    #[cfg(windows)]
    _parents: Vec<File>,
    #[cfg(unix)]
    directory: File,
}

impl Target {
    // The caller has already rejected absolute paths, aliases, separators
    // inside components and parent traversal.
    #[cfg(windows)]
    pub(super) fn open(ws: &Workspace, relative: &Path, create: bool) -> Result<Self> {
        let mut path = ws.project.clone();
        // Publishing a child needs write sharing on the parent. Withhold
        // delete sharing so the directory cannot be renamed mid-operation.
        let root = directory(&path, 1 | 2)?;
        if !same_file(&root, &ws.identity)? {
            return Err(Error::Changed);
        }
        let mut parents = vec![root];
        for part in relative.parent().ok_or(Error::Invalid)? {
            path.push(part);
            if !path.try_exists()? {
                if !create {
                    return Err(Error::Changed);
                }
                fs::create_dir(&path)?;
            }
            parents.push(directory(&path, 1 | 2)?);
        }
        path.push(relative.file_name().ok_or(Error::Invalid)?);
        Ok(Self {
            original: path.clone(),
            path,
            _parents: parents,
        })
    }

    #[cfg(target_os = "linux")]
    pub(super) fn open(ws: &Workspace, relative: &Path, create: bool) -> Result<Self> {
        use rustix::fs::{Mode, OFlags, ResolveFlags, mkdirat, openat2};
        use std::os::fd::AsRawFd;
        let mut directory = ws.identity.try_clone()?;
        for part in relative.parent().ok_or(Error::Invalid)? {
            let open = || {
                openat2(
                    &directory,
                    part,
                    OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::RDONLY,
                    Mode::empty(),
                    ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
                )
            };
            directory = match open() {
                Err(rustix::io::Errno::NOENT) if create => {
                    mkdirat(&directory, part, Mode::RWXU).map_err(io::Error::from)?;
                    open().map_err(io::Error::from)?
                }
                Err(rustix::io::Errno::NOENT) => return Err(Error::Changed),
                result => result.map_err(io::Error::from)?,
            }
            .into();
        }
        let path = PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()))
            .join(relative.file_name().ok_or(Error::Invalid)?);
        Ok(Self {
            path,
            original: ws.project.join(relative),
            directory,
        })
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    pub(super) fn open(_ws: &Workspace, _relative: &Path, _create: bool) -> Result<Self> {
        Err(Error::Invalid)
    }

    pub(super) fn parent(&self) -> Result<&Path> {
        self.path.parent().ok_or(Error::Invalid)
    }

    pub(super) fn check(&self, expected: Option<&[u8]>) -> Result<Option<File>> {
        if self.parent()?.canonicalize()?.as_os_str()
            != self.original.parent().ok_or(Error::Invalid)?.as_os_str()
        {
            return Err(Error::Changed);
        }
        let meta = match fs::symlink_metadata(&self.path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound && expected.is_none() => return Ok(None),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(Error::Changed),
            Err(e) => return Err(e.into()),
        };
        let expected = expected.ok_or(Error::Changed)?;
        if !meta.is_file()
            || is_link(&meta)
            || self.path.canonicalize()?.as_os_str() != self.original.as_os_str()
        {
            return Err(Error::Invalid);
        }
        let file = open_file(&self.path)?;
        check_bytes(&file, expected)?;
        Ok(Some(file))
    }

    pub(super) fn publish(
        &self,
        mut temp: tempfile::NamedTempFile,
        prior: Option<File>,
        expected: Option<&[u8]>,
    ) -> Result<()> {
        if !open_file(temp.path())
            .is_ok_and(|file| same_file(&file, temp.as_file()).unwrap_or(false))
        {
            // Do not delete a different writer's file on this error path.
            temp.disable_cleanup(true);
            return Err(Error::Changed);
        }
        match (prior, self.check(expected)?) {
            (None, None) => {
                temp.persist_noclobber(&self.path).map_err(|e| e.error)?;
            }
            (Some(a), Some(b)) if same_file(&a, &b)? => {
                // MoveFileExW cannot replace an open destination on Windows.
                drop((a, b));
                temp.persist(&self.path).map_err(|e| e.error)?;
            }
            _ => return Err(Error::Changed),
        }
        #[cfg(unix)]
        self.directory.sync_all()?;
        Ok(())
    }

    pub(super) fn archive(&self, bytes: &[u8], destination: &Path) -> Result<()> {
        let original = self.check(Some(bytes))?.ok_or(Error::Changed)?;
        match fs::rename(&self.path, destination) {
            Ok(()) => {
                let saved = open_file(destination)?;
                if !same_file(&original, &saved)? {
                    return Err(Error::Changed);
                }
                check_bytes(&saved, bytes)?;
            }
            Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
                self.copy_to_archive(original, bytes, destination)?;
            }
            Err(e) => return Err(e.into()),
        }
        #[cfg(unix)]
        self.directory.sync_all()?;
        Ok(())
    }

    // Copy and sync before moving the original to a private holding
    // directory on its own volume. Keep both on error.
    fn copy_to_archive(&self, original: File, bytes: &[u8], destination: &Path) -> Result<()> {
        let mut copy = File::create_new(destination)?;
        copy.write_all(bytes)?;
        copy.sync_all()?;
        drop(copy);
        check_bytes(&open_file(destination)?, bytes)?;
        #[cfg(unix)]
        File::open(destination.parent().ok_or(Error::Invalid)?)?.sync_all()?;
        let holding = private_dir(self.parent()?)?.keep();
        let saved = holding.join("saved");
        fs::rename(&self.path, &saved)?;
        let moved = open_file(&saved)?;
        if !same_file(&original, &moved)? {
            return Err(Error::Changed);
        }
        check_bytes(&moved, bytes)?;
        drop(moved);
        drop(original);
        fs::remove_file(&saved)?;
        fs::remove_dir(holding)?;
        Ok(())
    }
}

fn check_bytes(file: &File, expected: &[u8]) -> Result<()> {
    if file.metadata()?.len() != expected.len() as u64 {
        return Err(Error::Changed);
    }
    let mut actual = Vec::new();
    file.take(expected.len() as u64 + 1)
        .read_to_end(&mut actual)?;
    if expected != actual {
        return Err(Error::Changed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cross_volume_copy_path_verifies_the_archive_without_overwriting_it() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let project = tmp.path().join("project");
        fs::create_dir(&project)?;
        let ws = Workspace::open(&project, &tmp.path().join("shadow"))?;
        let path = project.join("created");
        let saved = ws.shadow.join("stored");
        let target = Target::open(&ws, Path::new("created"), false)?;
        fs::write(&path, b"first")?;
        target.copy_to_archive(open_file(&path)?, b"first", &saved)?;
        assert!(!path.exists());
        fs::write(&path, b"second")?;
        assert!(
            target
                .copy_to_archive(open_file(&path)?, b"second", &saved)
                .is_err()
        );
        assert_eq!(fs::read(saved)?, b"first");
        assert_eq!(fs::read(path)?, b"second");
        Ok(())
    }

    #[test]
    fn a_replaced_staging_path_is_neither_published_nor_cleaned_up() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let project = tmp.path().join("project");
        fs::create_dir(&project)?;
        let ws = Workspace::open(&project, &tmp.path().join("shadow"))?;
        let target = Target::open(&ws, Path::new("new"), true)?;
        let staged = tempfile::NamedTempFile::new_in(target.parent()?)?;
        let name = staged.path().to_owned();
        fs::rename(&name, project.join("moved"))?;
        fs::write(&name, b"other writer")?;
        assert!(target.publish(staged, None, None).is_err());
        assert_eq!(fs::read(name)?, b"other writer");
        assert!(!project.join("new").exists());
        Ok(())
    }

    #[test]
    fn a_new_file_with_the_same_bytes_is_not_the_one_that_was_checked() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let project = tmp.path().join("project");
        fs::create_dir(&project)?;
        let ws = Workspace::open(&project, &tmp.path().join("shadow"))?;
        let path = project.join("file");
        fs::write(&path, b"old")?;
        let target = Target::open(&ws, Path::new("file"), false)?;
        let first = target.check(Some(b"old"))?;
        let mut staged = tempfile::NamedTempFile::new_in(target.parent()?)?;
        staged.write_all(b"replacement")?;
        fs::rename(&path, project.join("moved"))?;
        fs::write(&path, b"old")?;
        assert!(matches!(
            target.publish(staged, first, Some(b"old")),
            Err(Error::Changed)
        ));
        assert_eq!(fs::read(path)?, b"old");
        Ok(())
    }
}
