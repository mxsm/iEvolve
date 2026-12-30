//! A process crash drops the MXC job handle but skips Rust destructors.
//! Keep a host-only lease outside both grants, before copying any user data.
use super::{absolute, unavailable};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

pub(super) const CACHE: &str = "ievolve-mxc-v1";
const PREFIX: &str = "run-";
const RANDOM: usize = 22;
const LEASE: &str = "owner";
const SLOTS: [&str; 3] = ["work", "scratch", "fixture"];
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const BACKUP_SEMANTICS: u32 = 0x0200_0000;

// Keep directory names stable during validation and descent. Never open
// through a junction or symlink, including one substituted for the cache.
pub(super) fn pin(path: &Path) -> io::Result<File> {
    let file = File::options()
        .read(true)
        .share_mode(1 | 2)
        .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS)
        .open(path)?;
    if !file.metadata()?.is_dir()
        || winapi_util::file::information(&file)?.file_attributes() & 0x400 != 0
    {
        return Err(unavailable());
    }
    Ok(file)
}

pub(super) fn identity(file: &File) -> io::Result<String> {
    let info = winapi_util::file::information(file)?;
    Ok(format!(
        "{:08x}-{:016x}",
        info.volume_serial_number(),
        info.file_index()
    ))
}

struct Owner {
    root: File,
    ticket: File,
}

impl Owner {
    fn open(path: &Path, new: bool) -> io::Result<Self> {
        let root = pin(path)?;
        let ticket = File::options()
            .read(true)
            .write(new)
            .create_new(new)
            .share_mode(0)
            .custom_flags(OPEN_REPARSE_POINT)
            .open(path.join(LEASE))?;
        let info = winapi_util::file::information(&ticket)?;
        if !ticket.metadata()?.is_file()
            || info.number_of_links() != 1
            || info.file_attributes() & 0x400 != 0
        {
            return Err(unavailable());
        }
        Ok(Self { root, ticket })
    }

    fn header(&self, path: &Path) -> io::Result<String> {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(unavailable)?;
        Ok(format!(
            "{CACHE} {name} {} {}",
            identity(&self.root)?,
            identity(&self.ticket)?
        ))
    }

    fn create(path: &Path) -> io::Result<Self> {
        let mut owner = Self::open(path, true)?;
        let mut record = owner.header(path)?;
        for name in SLOTS {
            let slot = path.join(name);
            fs::create_dir(&slot)?;
            record.push('\n');
            record.push_str(&identity(&pin(&slot)?)?);
        }
        owner.ticket.write_all(record.as_bytes())?;
        owner.ticket.sync_data()?;
        Ok(owner)
    }

    fn remove(mut self, path: &Path) -> io::Result<()> {
        self.ticket.rewind()?;
        let mut record = String::new();
        (&mut self.ticket).take(513).read_to_string(&mut record)?;
        let mut lines = record.split('\n');
        if record.len() > 512 || lines.next() != Some(&self.header(path)?) {
            return Err(unavailable());
        }
        // Validate every surviving slot before deleting anything. An earlier
        // removal may have been interrupted between slots by an open file.
        let mut slots = Vec::new();
        for name in SLOTS {
            let slot = path.join(name);
            let expected = lines.next().ok_or_else(unavailable)?;
            match pin(&slot) {
                Ok(dir) if identity(&dir)? == expected => slots.push((slot, dir)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                _ => return Err(unavailable()),
            }
        }
        if lines.next().is_some() {
            return Err(unavailable());
        }
        for (slot, guard) in slots {
            for entry in fs::read_dir(&slot)? {
                let entry = entry?;
                if entry.metadata()?.file_attributes() & 0x10 != 0 {
                    // std removes links themselves, never their targets.
                    fs::remove_dir_all(entry.path())?;
                } else {
                    fs::remove_file(entry.path())?;
                }
            }
            drop(guard);
            fs::remove_dir(slot)?;
        }
        drop(self.ticket);
        fs::remove_file(path.join(LEASE))?;
        drop(self.root);
        fs::remove_dir(path)
    }
}

fn recover(cache: &Path) -> io::Result<()> {
    // Keep unrelated entries, unrecognized versions, busy leases and failed
    // removals. A later launch can retry without depending on a PID or time.
    for entry in fs::read_dir(cache)?.take(128).flatten() {
        if let Some(name) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.strip_prefix(PREFIX))
            && name.len() == RANDOM
            && name.bytes().all(|b| b.is_ascii_alphanumeric())
            && let Ok(owner) = Owner::open(&entry.path(), false)
        {
            let _ = owner.remove(&entry.path());
        }
    }
    Ok(())
}

pub(super) struct CopyRoot {
    path: PathBuf,
    owner: Option<Owner>,
    _cache: File,
}

impl CopyRoot {
    pub(super) fn new(local: &Path) -> io::Result<Self> {
        let path = local.join(CACHE);
        if let Err(e) = fs::create_dir(&path)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e);
        }
        let cache = pin(&path)?;
        absolute(path.as_os_str())?;
        recover(&path)?;
        let temp = tempfile::Builder::new()
            .prefix(PREFIX)
            .rand_bytes(RANDOM)
            .tempdir_in(path)?;
        let owner = Owner::create(temp.path())?;
        Ok(Self {
            path: temp.keep(),
            owner: Some(owner),
            _cache: cache,
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn close(mut self) -> io::Result<()> {
        self.owner
            .take()
            .ok_or_else(unavailable)?
            .remove(&self.path)
    }
}

impl Drop for CopyRoot {
    fn drop(&mut self) {
        if let Some(owner) = self.owner.take() {
            let _ = owner.remove(&self.path);
        }
    }
}

#[cfg(test)]
mod tests;
