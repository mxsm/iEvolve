//! OS locks and a UTC daily allowance shared by all projects in a profile.
use crate::{
    Exclusive, StoreError,
    consent::{self, ConsentStore},
};
use rusqlite::{Connection, OpenFlags};
use std::{
    fs::{self, File, TryLockError},
    io,
    path::{Component, Path, PathBuf},
};

/// Hold a shared lease for the lifetime of each foreground task.
#[must_use]
pub struct Foreground {
    _lease: Exclusive,
}

/// One background step. No database or catalog lock survives a method call.
#[must_use]
pub struct Worker {
    _lease: Exclusive,
    home: PathBuf,
    pending: Option<(u64, u64)>,
}

fn home_dir(home: &Path) -> Result<(), StoreError> {
    if !home.is_absolute() || home.components().any(|p| p == Component::ParentDir) {
        return Err(StoreError::Corrupt);
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        if !matches!(home.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        {
            return Err(StoreError::Corrupt);
        }
    }
    for dir in home.ancestors().collect::<Vec<_>>().into_iter().rev() {
        match fs::symlink_metadata(dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                consent::create_directory(dir)?;
                crate::check_dir(dir)?;
            }
            Ok(meta) if meta.is_dir() && !consent::is_link(&meta) => {}
            _ => return Err(StoreError::Corrupt),
        }
    }
    Ok(())
}

fn private_file(home: &Path, name: &str) -> Result<File, StoreError> {
    home_dir(home)?;
    let path = home.join(name);
    crate::check_file(&path)?;
    consent::checked_file(&path, true)
        .map_err(|_| StoreError::Corrupt)?
        .ok_or(StoreError::Corrupt)
}

fn try_exclusive(file: File) -> Result<Exclusive, StoreError> {
    file.try_lock().map_err(|e| match e {
        TryLockError::WouldBlock => StoreError::Busy,
        TryLockError::Error(e) => StoreError::Io(e),
    })?;
    Ok(Exclusive(file))
}

fn integer(value: u64) -> Result<i64, StoreError> {
    i64::try_from(value).map_err(|_| StoreError::InvalidQueue)
}

impl ConsentStore {
    pub fn foreground(&self) -> Result<Foreground, StoreError> {
        let file = private_file(self.config_root(), "foreground.lock")?;
        file.lock_shared()?;
        Ok(Foreground {
            _lease: Exclusive(file),
        })
    }

    /// Probe only. A foreground task can start while a worker is running.
    pub fn foreground_active(&self) -> Result<bool, StoreError> {
        match try_exclusive(private_file(self.config_root(), "foreground.lock")?) {
            Ok(_) => Ok(false),
            Err(StoreError::Busy) => Ok(true),
            Err(e) => Err(e),
        }
    }

    pub fn worker(&self) -> Result<Worker, StoreError> {
        let home = self.config_root();
        Ok(Worker {
            _lease: try_exclusive(private_file(home, "worker.lock")?)?,
            home: home.to_owned(),
            pending: None,
        })
    }

    pub fn background_spent(&self, day: u64) -> Result<u64, StoreError> {
        ledger(self.config_root(), |db| {
            let spent: i64 = db.query_row(
                "SELECT coalesce((SELECT spent FROM daily WHERE day=?1), 0)",
                [integer(day)?],
                |row| row.get(0),
            )?;
            spent.try_into().map_err(|_| StoreError::Corrupt)
        })
    }
}

// Serialize file validation with SQLite opens. Closing a second descriptor
// can release process-scoped SQLite locks on Unix.
fn ledger<T>(
    home: &Path,
    operation: impl FnOnce(&Connection) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let lock = private_file(home, "usage.lock")?;
    lock.lock()?;
    let _lease = Exclusive(lock);
    for suffix in ["-journal", "-shm", "-wal"] {
        let path = home.join(format!("background.db{suffix}"));
        crate::check_file(&path)?;
        consent::checked_file(&path, false).map_err(|_| StoreError::Corrupt)?;
    }
    drop(private_file(home, "background.db")?);
    let db = Connection::open_with_flags(
        home.join("background.db"),
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.execute_batch(
        "PRAGMA trusted_schema=OFF;
         PRAGMA synchronous=FULL;
         CREATE TABLE IF NOT EXISTS daily (
             day INTEGER PRIMARY KEY, spent INTEGER NOT NULL CHECK(spent >= 0)
         ) STRICT;",
    )?;
    operation(&db)
}

impl Worker {
    /// Charge the full ceiling before dispatch. A lost worker forfeits the refund.
    pub fn reserve(&mut self, day: u64, ceiling: u64, cap: u64) -> Result<bool, StoreError> {
        if self.pending.is_some() {
            return Err(StoreError::Busy);
        }
        let Some(room) = cap.checked_sub(ceiling) else {
            return Ok(false);
        };
        let granted = ledger(&self.home, |db| {
            Ok(db.execute(
                "INSERT INTO daily(day, spent) VALUES(?1, ?2)
                 ON CONFLICT(day) DO UPDATE SET spent=spent+excluded.spent WHERE spent<=?3",
                [integer(day)?, integer(ceiling)?, integer(room)?],
            )? == 1)
        })?;
        if granted {
            self.pending = Some((day, ceiling));
        }
        Ok(granted)
    }

    /// Refund at most once, against the day on which the step started.
    pub fn settle(&mut self, actual: u64) -> Result<(), StoreError> {
        let (day, ceiling) = self.pending.take().ok_or(StoreError::Corrupt)?;
        let refund = ceiling.checked_sub(actual).ok_or(StoreError::Corrupt)?;
        ledger(&self.home, |db| {
            if db.execute(
                "UPDATE daily SET spent=spent-?2 WHERE day=?1 AND spent>=?3",
                [integer(day)?, integer(refund)?, integer(ceiling)?],
            )? != 1
            {
                return Err(StoreError::Corrupt);
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    type Test = Result<(), StoreError>;

    #[test]
    fn foreground_leases_overlap_and_only_one_worker_can_run() -> Test {
        let temp = tempfile::tempdir()?;
        let first = ConsentStore::new(temp.path().to_owned());
        let other = ConsentStore::new(temp.path().to_owned());
        let worker = first.worker()?;
        assert!(!other.foreground_active()?);
        assert!(matches!(other.worker(), Err(StoreError::Busy)));
        let task = first.foreground()?;
        let another = other.foreground()?;
        assert!(first.foreground_active()?);
        drop(task);
        assert!(other.foreground_active()?);
        drop(another);
        assert!(!other.foreground_active()?);
        drop(worker);
        drop(other.worker()?);
        Ok(())
    }

    #[test]
    fn abandoned_reservations_stay_charged_across_workers_and_days() -> Test {
        let temp = tempfile::tempdir()?;
        let first = ConsentStore::new(temp.path().to_owned());
        let other = ConsentStore::new(temp.path().to_owned());
        assert_eq!(other.background_spent(7)?, 0);
        {
            let mut worker = first.worker()?;
            assert!(worker.reserve(7, 400, 500)?);
            assert_eq!(other.background_spent(7)?, 400);
            // An interrupted step never reported the actual cost.
        }
        let mut worker = other.worker()?;
        assert!(worker.settle(0).is_err());
        assert!(!worker.reserve(7, 101, 500)?);
        assert!(worker.reserve(7, 100, 500)?);
        assert_eq!(first.background_spent(7)?, 500);
        assert_eq!(first.background_spent(8)?, 0);
        assert!(worker.reserve(8, 10, 500).is_err());
        worker.settle(25)?;
        assert_eq!(first.background_spent(7)?, 425);
        assert!(worker.settle(0).is_err());
        assert!(worker.reserve(8, 500, 500)?);
        worker.settle(500)?;
        assert_eq!(first.background_spent(8)?, 500);
        assert!(!worker.reserve(7, 76, 500)?);
        assert_eq!(first.background_spent(7)?, 425);
        Ok(())
    }

    #[test]
    fn process_exit_releases_the_worker_but_not_its_charge() -> Test {
        const CHILD: &str = "IEVOLVE_TEST_EXIT_BACKGROUND";
        if std::env::var_os(CHILD).is_some() {
            let dir = std::env::current_dir()?;
            assert!(
                dir.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("iev-budget-"))
            );
            let store = ConsentStore::new(dir);
            assert!(store.foreground_active()?);
            let mut worker = store.worker()?;
            assert!(worker.reserve(9, 200, 500)?);
            // Bypass destructors, as in a crash immediately after dispatch.
            std::process::exit(73);
        }
        let temp = tempfile::Builder::new().prefix("iev-budget-").tempdir()?;
        let store = ConsentStore::new(temp.path().to_owned());
        let _task = store.foreground()?;
        let status = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "background::tests::process_exit_releases_the_worker_but_not_its_charge",
            ])
            .current_dir(temp.path())
            .env_clear()
            .env(CHILD, "1")
            .env("HOME", temp.path())
            .env("TEMP", temp.path())
            .env("TMPDIR", temp.path())
            .stdin(std::process::Stdio::null())
            .status()?;
        assert_eq!(status.code(), Some(73));
        assert_eq!(store.background_spent(9)?, 200);
        assert!(!store.worker()?.reserve(9, 301, 500)?);
        Ok(())
    }

    #[test]
    fn impossible_refunds_and_overflow_cannot_reduce_usage() -> Test {
        let root = tempfile::tempdir()?;
        let store = ConsentStore::new(root.path().into());
        let mut worker = store.worker()?;
        assert!(worker.reserve(9, 10, 10)?);
        assert!(worker.settle(11).is_err());
        assert!(worker.settle(0).is_err());
        assert_eq!(store.background_spent(9)?, 10);
        assert!(!worker.reserve(9, u64::MAX, 10)?);
        assert!(worker.reserve(10, 0, 0)?);
        worker.settle(0)?;
        assert_eq!(store.background_spent(10)?, 0);
        Ok(())
    }

    #[test]
    fn refuse_aliases_including_lock_and_sqlite_sidecar_files() -> Test {
        let temp = tempfile::tempdir()?;
        let outside = temp.path().join("other");
        fs::write(&outside, "unchanged")?;
        for name in [
            "foreground.lock",
            "worker.lock",
            "background.db",
            "background.db-journal",
            "background.db-shm",
            "background.db-wal",
        ] {
            let root = tempfile::tempdir()?;
            fs::hard_link(&outside, root.path().join(name))?;
            let store = ConsentStore::new(root.path().to_owned());
            let refused = match name {
                "foreground.lock" => {
                    store.foreground().is_err() && store.foreground_active().is_err()
                }
                "worker.lock" => store.worker().is_err(),
                _ => store.background_spent(1).is_err(),
            };
            assert!(refused, "{name}");
        }
        assert_eq!(fs::read(&outside)?, b"unchanged");
        let store = ConsentStore::new(temp.path().join("nested/../worker"));
        assert!(store.worker().is_err());
        assert!(!temp.path().join("nested").exists());
        Ok(())
    }

    #[test]
    fn do_not_create_state_through_a_linked_parent() -> Test {
        let temp = tempfile::tempdir()?;
        let root = tempfile::tempdir()?;
        let link = root.path().join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(temp.path(), &link)?;
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(temp.path(), &link)?;
        let store = ConsentStore::new(link.join("state"));
        assert!(store.foreground().is_err());
        assert!(store.worker().is_err());
        assert!(store.background_spent(8).is_err());
        assert!(!temp.path().join("state").exists());
        Ok(())
    }
}
