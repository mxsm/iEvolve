use cipher::Cipher;
use credentials::{Credentials, SystemCredentials};
use rusqlite::Connection;
use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
};

#[cfg(feature = "learning")]
pub mod background;
pub mod blob;
mod cipher;
pub mod consent;
#[cfg(feature = "learning")]
pub mod consolidation;
pub mod credentials;
pub mod database;
pub mod edits;
#[cfg(feature = "learning")]
pub mod eval;
pub mod evidence;
#[cfg(feature = "learning")]
mod excerpt;
mod expiry;
mod handoff;
mod holdout;
pub mod journal;
mod listing;
pub use listing::ListedSession;
pub mod memory;
mod pack_history;
#[cfg(feature = "learning")]
pub mod packs;
#[cfg(feature = "learning")]
pub mod practice;
#[cfg(feature = "learning")]
pub mod proposals;
#[cfg(feature = "learning")]
pub mod queue;
pub mod redact;
#[cfg(feature = "learning")]
pub mod retrospective;
mod search;
pub mod submissions;
mod watch;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("storage I/O failed")]
    Io(#[from] std::io::Error),
    #[error("database operation failed")]
    Sql(#[from] rusqlite::Error),
    #[error("store data is corrupted or unauthenticated")]
    Corrupt,
    #[error("storage credential unavailable")]
    Credential,
    #[error("store or session already in use")]
    Busy,
    #[error("unknown session")]
    Missing,
    #[error("invalid memory request or stale deletion preview")]
    InvalidMemory,
    #[cfg(feature = "learning")]
    #[error("invalid queue operation")]
    InvalidQueue,
    #[cfg(feature = "learning")]
    #[error("invalid pack or conflicting version")]
    InvalidPack,
    #[cfg(feature = "learning")]
    #[error("project pack limit reached")]
    PackLimit,
    #[cfg(feature = "learning")]
    #[error("invalid, missing or conflicting evaluation task")]
    InvalidEvaluation,
}

/// An owned journal with an exclusive session lock, independent of the catalog.
pub type Controller = journal::Journal<'static>;

pub struct Store {
    root: PathBuf,
    db: Connection,
    cipher: Cipher,
    _lock: Exclusive,
}

impl Store {
    /// An idle worker can hold the catalog briefly as a foreground task
    /// starts. Never wait on the separate session writer lock.
    pub fn for_session(root: &Path, vault: &dyn Credentials) -> Result<Self, StoreError> {
        if cfg!(feature = "learning") {
            Self::wait_in(root, vault)
        } else {
            Self::open_in(root, vault)
        }
    }

    pub fn open(root: &Path) -> Result<Self, StoreError> {
        Self::open_in(root, &SystemCredentials)
    }

    /// Use only a dedicated, user-owned project state directory outside the workspace.
    pub fn open_in(root: &Path, vault: &dyn Credentials) -> Result<Self, StoreError> {
        private_dir(root)?;
        let lock = exclusive(&root.join("store.lock"))?;
        let sessions = root.join("sessions");
        let blobs = root.join("blobs");
        private_dir(&sessions)?;
        private_dir(&blobs)?;
        let path = root.join("state.db");
        check_file(&path)?;
        let db = database::open(&path)?;
        // Do not run garbage collection against a lost or empty catalog.
        if !db.prepare("SELECT 1 FROM store_key")?.exists([])?
            && (fs::read_dir(&sessions)?.next().is_some() || fs::read_dir(&blobs)?.next().is_some())
        {
            return Err(StoreError::Corrupt);
        }
        let cipher = Cipher::load(&db, vault)?;
        blob::cleanup(&blobs, &db)?;
        cleanup_journals(&sessions, &db)?;
        let store = Self {
            root: root.into(),
            db,
            cipher,
            _lock: lock,
        };
        store.import_pack_decisions()?;
        store.expire_evidence()?;
        store.expire_journals()?;
        store.cleanup_erased_journals()?;
        Ok(store)
    }

    /// Serialize independent short catalog operations without holding the
    /// lock across a provider call or an interactive prompt.
    pub fn wait_in(root: &Path, vault: &dyn Credentials) -> Result<Self, StoreError> {
        let start = std::time::Instant::now();
        loop {
            match Self::open_in(root, vault) {
                Err(StoreError::Busy) if start.elapsed() < std::time::Duration::from_secs(5) => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                result => return result,
            }
        }
    }

    pub fn create_session(&self) -> Result<String, StoreError> {
        let dir = self.root.join("sessions");
        private_dir(&dir)?;
        let id = cipher::random_id()?;
        let file = tempfile::Builder::new()
            .prefix(".journal-")
            .rand_bytes(16)
            .tempfile_in(&dir)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(dir.join(format!("{id}.log")))
            .map_err(|e| e.error)?;
        #[cfg(unix)]
        File::open(&dir)?.sync_all()?;
        self.db
            .execute("INSERT INTO session(id) VALUES(?1)", [&id])?;
        watch::publish(&dir, &self.db, &id, &self.cipher)?;
        Ok(id)
    }

    /// Keep the exclusive catalog lock and also exclude detached controllers.
    pub fn journal(&mut self, id: &str) -> Result<journal::Journal<'_>, StoreError> {
        writer(
            &self.root,
            &self.db,
            id,
            journal::Key::Borrowed(&self.cipher),
        )
    }

    /// Release the catalog lock only after acquiring this session's writer lock.
    pub fn control(self, id: &str) -> Result<Controller, StoreError> {
        writer(&self.root, &self.db, id, journal::Key::Owned(self.cipher))
    }
}

fn writer<'a>(
    root: &Path,
    db: &Connection,
    id: &str,
    key: journal::Key<'a>,
) -> Result<journal::Journal<'a>, StoreError> {
    if !cipher::valid_id(id)
        || !db
            .prepare("SELECT 1 FROM session WHERE id=?1 AND erased=0")?
            .exists([id])?
    {
        return Err(StoreError::Missing);
    }
    let dir = root.join("sessions");
    check_dir(&dir)?;
    // On Windows locking the log itself would also prevent reading it.
    let lock = exclusive(&dir.join(format!("{id}.lock")))?;
    let registered = watch::verified(&dir, id, &key)?;
    let path = dir.join(format!("{id}.log"));
    check_file(&path)?;
    let file = OpenOptions::new().read(true).write(true).open(path)?;
    let journal = journal::Journal::writer(file, lock, key, id)?;
    // Existing sessions predate observer metadata. Publish it only after
    // authenticating their journal with the stored key.
    if !registered {
        watch::publish(&dir, db, id, &journal.cipher)?;
    }
    Ok(journal)
}

struct Exclusive(File);

impl Drop for Exclusive {
    fn drop(&mut self) {
        // An unrelated fork can hold a duplicate until exec. End ownership
        // here instead of relying on the last descriptor being closed.
        let _ = self.0.unlock();
    }
}

fn exclusive(path: &Path) -> Result<Exclusive, StoreError> {
    check_file(path)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    lock.try_lock().map_err(|e| match e {
        std::fs::TryLockError::WouldBlock => StoreError::Busy,
        std::fs::TryLockError::Error(err) => StoreError::Io(err),
    })?;
    Ok(Exclusive(lock))
}

fn check_file(path: &Path) -> Result<(), StoreError> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && !consent::is_link(&m) => Ok(()),
        Ok(_) => Err(StoreError::Corrupt),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn private_dir(path: &Path) -> Result<(), StoreError> {
    fs::create_dir_all(path)?;
    check_dir(path)
}

fn check_dir(path: &Path) -> Result<(), StoreError> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || consent::is_link(&meta) {
        return Err(StoreError::Corrupt);
    }
    Ok(())
}

fn cleanup_journals(dir: &Path, db: &Connection) -> Result<(), StoreError> {
    let mut known = db.prepare("SELECT 1 FROM session WHERE id=?1")?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let meta = fs::symlink_metadata(entry.path())?;
        if !meta.is_file() || consent::is_link(&meta) {
            continue;
        }
        if let Some(id) = name.strip_suffix(".log") {
            if cipher::valid_id(id) && !known.exists([id])? {
                fs::remove_file(entry.path())?;
            }
        } else if name
            .strip_prefix(".journal-")
            .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod control_tests;
#[cfg(test)]
mod tests;
