//! Only a single validated component is ever resolved below an open directory.
use std::{
    fs::{self, File},
    io,
    path::Path,
};

pub(super) fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

pub(super) struct Directory {
    handle: File,
    path: std::path::PathBuf,
}

impl Directory {
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn project(project: &Path) -> io::Result<Self> {
        if !fs::symlink_metadata(project)?.is_dir() {
            return Err(denied());
        }
        let path = project.canonicalize()?;
        if path.iter().any(|part| part.eq_ignore_ascii_case(".git")) {
            return Err(denied());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            use std::path::{Component, Prefix};
            if fs::symlink_metadata(project)?.file_attributes() & REPARSE_POINT != 0
                || !matches!(path.components().next(), Some(Component::Prefix(p))
                    if matches!(p.kind(), Prefix::VerbatimDisk(_) | Prefix::Disk(_)))
            {
                return Err(denied());
            }
            // Hold the original identity across calls without interfering with
            // other users of the directory while the model is thinking.
            let handle = Self::open(&path, true, 1 | 2 | 4)?;
            Ok(Self { path, handle })
        }
        #[cfg(unix)]
        {
            use rustix::fs::{Mode, OFlags, open};
            let handle = open(
                &path,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            Ok(Self {
                handle: handle.into(),
                path,
            })
        }
    }
}

#[cfg(windows)]
const REPARSE_POINT: u32 = 0x400;

#[cfg(windows)]
impl Directory {
    const SHARE_READ: u32 = 1;

    pub(super) fn pin_project(&self) -> io::Result<Self> {
        let handle = Self::open(&self.path, true, Self::SHARE_READ)?;
        let original = winapi_util::file::information(&self.handle)?;
        let current = winapi_util::file::information(&handle)?;
        if original.volume_serial_number() != current.volume_serial_number()
            || original.file_index() != current.file_index()
        {
            return Err(denied());
        }
        Ok(Self {
            path: self.path.clone(),
            handle,
        })
    }

    fn open(path: &Path, directory: bool, share: u32) -> io::Result<File> {
        use std::os::windows::fs::OpenOptionsExt;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        // Keep every parent pinned without write/delete sharing until its
        // children have been processed. Do not follow the last component.
        let flags = if directory { BACKUP_SEMANTICS } else { 0 };
        let file = fs::OpenOptions::new()
            .read(true)
            .share_mode(share)
            .custom_flags(OPEN_REPARSE_POINT | flags)
            .open(path)?;
        let info = winapi_util::file::information(&file)?;
        if info.file_attributes() & u64::from(REPARSE_POINT) != 0
            || file.metadata()?.is_dir() != directory
            || (!directory && (!file.metadata()?.is_file() || info.number_of_links() != 1))
            || path.canonicalize()?.as_os_str() != path.as_os_str()
        {
            return Err(denied());
        }
        Ok(file)
    }

    pub(super) fn child(&self, name: &str) -> io::Result<Self> {
        let path = self.path.join(name);
        let handle = Self::open(&path, true, Self::SHARE_READ)?;
        Ok(Self { path, handle })
    }

    pub(super) fn file(&self, name: &str) -> io::Result<File> {
        Self::open(&self.path.join(name), false, Self::SHARE_READ)
    }

    pub(super) fn is_dir(&self, name: &str) -> io::Result<bool> {
        use std::os::windows::fs::MetadataExt;
        let path = self.path.join(name);
        let meta = fs::symlink_metadata(path)?;
        if meta.file_attributes() & REPARSE_POINT != 0 || !(meta.is_dir() || meta.is_file()) {
            return Err(denied());
        }
        Ok(meta.is_dir())
    }

    pub(super) fn names(&self) -> io::Result<impl Iterator<Item = io::Result<String>>> {
        Ok(fs::read_dir(&self.path)?
            .map(|entry| Ok(entry?.file_name().into_string().unwrap_or_default())))
    }
}

#[cfg(unix)]
impl Directory {
    pub(super) fn pin_project(&self) -> io::Result<Self> {
        use std::os::unix::fs::MetadataExt;
        let pinned = Self::project(&self.path)?;
        let original = self.handle.metadata()?;
        let current = pinned.handle.metadata()?;
        if original.dev() != current.dev() || original.ino() != current.ino() {
            return Err(denied());
        }
        Ok(pinned)
    }

    fn open(&self, name: &str, directory: bool) -> io::Result<File> {
        use rustix::fs::{Mode, OFlags};
        let mut flags =
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
        if directory {
            flags |= OFlags::DIRECTORY;
        }
        #[cfg(target_os = "linux")]
        let fd = {
            use rustix::fs::{ResolveFlags, openat2};
            openat2(
                &self.handle,
                name,
                flags,
                Mode::empty(),
                ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
            )?
        };
        #[cfg(not(target_os = "linux"))]
        let fd = rustix::fs::openat(&self.handle, name, flags, Mode::empty())?;
        Ok(fd.into())
    }

    pub(super) fn child(&self, name: &str) -> io::Result<Self> {
        Ok(Self {
            handle: self.open(name, true)?,
            path: self.path.join(name),
        })
    }

    pub(super) fn file(&self, name: &str) -> io::Result<File> {
        use std::os::unix::fs::MetadataExt;
        let file = self.open(name, false)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 {
            return Err(denied());
        }
        Ok(file)
    }

    pub(super) fn is_dir(&self, name: &str) -> io::Result<bool> {
        use rustix::fs::{AtFlags, FileType, statat};
        let stat = statat(&self.handle, name, AtFlags::SYMLINK_NOFOLLOW)?;
        match FileType::from_raw_mode(stat.st_mode) {
            FileType::Directory => Ok(true),
            FileType::RegularFile if stat.st_nlink == 1 => Ok(false),
            _ => Err(denied()),
        }
    }

    pub(super) fn names(&self) -> io::Result<impl Iterator<Item = io::Result<String>>> {
        let entries = rustix::fs::Dir::read_from(&self.handle)?;
        // Match read_dir on Windows. The two navigation entries are
        // neither project inputs nor filtered project paths.
        Ok(entries
            .filter(|entry| {
                !entry
                    .as_ref()
                    .is_ok_and(|e| matches!(e.file_name().to_bytes(), b"." | b".."))
            })
            .map(|entry| Ok(entry?.file_name().to_str().unwrap_or_default().to_owned())))
    }
}
