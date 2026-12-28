//! Read project session metadata without opening a controller or the credential vault.
use crate::{Store, StoreError, check_dir, cipher, consent, database};
use rusqlite::{Connection, OpenFlags};
use std::{
    fs::{Metadata, TryLockError},
    io::ErrorKind,
    path::{Component, Path},
    time::SystemTime,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedSession {
    pub id: String,
    pub created_at: i64,
    pub writing: bool,
    pub journal_len: u64,
    pub journal_modified: SystemTime,
}

impl Store {
    /// Visible sessions in reverse creation order, including sessions with a live writer.
    pub fn listed_sessions(root: &Path) -> Result<Vec<ListedSession>, StoreError> {
        if !directory(root)? {
            return Ok(Vec::new());
        }
        let Some(mode) = catalog_mode(root)? else {
            return Ok(Vec::new());
        };
        let sessions = root.join("sessions");
        check_dir(&sessions)?;
        let path = root.join("state.db");
        let rows = {
            let db = match mode {
                CatalogMode::Wal => database::read_only(&path)?,
                CatalogMode::Idle(..) => idle_catalog(&path)?,
            };
            let mut query = db.prepare(
                "SELECT id,created_at FROM session
                 WHERE erased=0 AND (evaluation_split IS NULL OR evaluation_split='practice')
                 ORDER BY created_at DESC,rowid DESC",
            )?;
            query
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        // An idle read must never ignore a new WAL or a concurrent checkpoint.
        if matches!(mode, CatalogMode::Idle(..)) && catalog_mode(root)? != Some(mode) {
            return Err(StoreError::Busy);
        }
        rows.into_iter()
            .map(|(id, created_at)| {
                if !cipher::valid_id(&id) {
                    return Err(StoreError::Corrupt);
                }
                let log =
                    regular(&sessions.join(format!("{id}.log")))?.ok_or(StoreError::Corrupt)?;
                Ok(ListedSession {
                    writing: probe(&sessions.join(format!("{id}.lock")))?,
                    journal_len: log.len(),
                    journal_modified: log.modified()?,
                    id,
                    created_at,
                })
            })
            .collect()
    }

    /// Probe an existing exclusive lease. A negative result never grants ownership.
    pub fn is_locked(path: &Path) -> Result<bool, StoreError> {
        if !directory(path.parent().ok_or(StoreError::Corrupt)?)? {
            return Ok(false);
        }
        probe(path)
    }
}

fn directory(path: &Path) -> Result<bool, StoreError> {
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(StoreError::Corrupt);
    }
    for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        match check_dir(ancestor) {
            Err(StoreError::Io(e)) if e.kind() == ErrorKind::NotFound => return Ok(false),
            result => result?,
        }
    }
    Ok(true)
}

fn probe(path: &Path) -> Result<bool, StoreError> {
    let Some(file) = consent::checked_file(path, false).map_err(|_| StoreError::Corrupt)? else {
        return Ok(false);
    };
    match file.try_lock_shared() {
        Ok(()) => {
            file.unlock()?;
            Ok(false)
        }
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

// On Unix, opening and closing a second handle to the database or shared
// memory can release another SQLite connection's process-wide file locks.
fn regular(path: &Path) -> Result<Option<Metadata>, StoreError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() && meta.nlink() == 1 => Ok(Some(meta)),
            Ok(_) => Err(StoreError::Corrupt),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    #[cfg(windows)]
    {
        let file = consent::checked_file(path, false).map_err(|_| StoreError::Corrupt)?;
        Ok(file.map(|f| f.metadata()).transpose()?)
    }
}

#[derive(PartialEq, Eq)]
enum CatalogMode {
    Idle(u64, SystemTime),
    Wal,
}

fn catalog_mode(root: &Path) -> Result<Option<CatalogMode>, StoreError> {
    let db = regular(&root.join("state.db"))?;
    let wal = regular(&root.join("state.db-wal"))?;
    let shm = regular(&root.join("state.db-shm"))?;
    if regular(&root.join("state.db-journal"))?.is_some() {
        return Err(StoreError::Busy);
    }
    match (db, wal, shm) {
        (None, None, None) => Ok(None),
        (Some(db), None, None) => Ok(Some(CatalogMode::Idle(db.len(), db.modified()?))),
        (Some(_), Some(_), Some(_)) => Ok(Some(CatalogMode::Wal)),
        // Recovery or a transition is in progress. Never create a missing
        // side file or fall back to a possibly out-of-date checkpoint.
        _ => Err(StoreError::Busy),
    }
}

// A normal read-only open can create -wal and -shm for a cleanly closed
// database. Use immutable only for a checkpoint with no side files.
fn idle_catalog(path: &Path) -> Result<Connection, StoreError> {
    let path = path.to_str().ok_or(StoreError::Corrupt)?;
    #[cfg(windows)]
    let path = format!(
        "/{}",
        path.strip_prefix(r"\\?\")
            .unwrap_or(path)
            .replace('\\', "/")
    );
    let escaped = path
        .replace('%', "%25")
        .replace('?', "%3F")
        .replace('#', "%23");
    let db = Connection::open_with_flags(
        format!("file:{escaped}?immutable=1"),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NOFOLLOW
            | OpenFlags::SQLITE_OPEN_URI,
    )?;
    Ok(database::read_snapshot(db)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{exclusive, tests::Vault};
    use std::fs;

    type Test = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn live_catalog_reads_committed_exclusions_and_leaves_writers_alone() -> Test {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mut store = Store::open_in(root, &Vault::default())?;
        let older = store.create_session()?;
        let newer = store.create_session()?;
        let erased = store.create_session()?;
        let hidden = store.create_session()?;
        store.db.execute(
            "UPDATE session SET created_at=unixepoch('2025-08-01'),evaluation_split='practice'
             WHERE id=?1",
            [&older],
        )?;
        store.db.execute(
            "UPDATE session SET created_at=unixepoch('2025-09-01') WHERE id=?1",
            [&newer],
        )?;
        // Both exclusions are newer than the last checkpoint in the database file.
        store.db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
        store
            .db
            .execute("UPDATE session SET erased=1 WHERE id=?1", [&erased])?;
        store.db.execute(
            "UPDATE session SET evaluation_split='holdout' WHERE id=?1",
            [&hidden],
        )?;
        for id in [&hidden, &erased] {
            fs::remove_file(root.join("sessions").join(format!("{id}.log")))?;
        }
        let controller = root.join(format!("{newer}.controller"));
        let lease = exclusive(&controller)?;
        let mut writer = store.journal(&newer)?;
        writer.append(b"first")?;
        let rows = Store::listed_sessions(root)?;
        let [first, second] = rows.as_slice() else {
            return Err("expected only the two visible sessions".into());
        };
        assert_eq!(first.id, newer);
        assert_eq!(second.id, older);
        assert!(first.created_at > second.created_at);
        assert!(first.writing);
        assert!(!second.writing);
        assert!(Store::is_locked(&controller)?);
        assert!(exclusive(&controller).is_err());
        assert!(!root.join("sessions").join(format!("{older}.lock")).exists());
        writer.append(b"second")?;
        let log = root.join("sessions").join(format!("{newer}.log"));
        let stamp = fs::metadata(log)?;
        let updated = Store::listed_sessions(root)?;
        assert!(updated[0].journal_len > first.journal_len);
        assert_eq!(updated[0].journal_len, stamp.len());
        assert_eq!(updated[0].journal_modified, stamp.modified()?);
        drop(writer);
        drop(lease);
        assert!(!Store::listed_sessions(root)?[0].writing);
        assert!(!Store::is_locked(&controller)?);
        let _next = exclusive(&controller)?;
        store.journal(&newer)?.append(b"third")?;
        Ok(())
    }

    #[test]
    fn absent_and_closed_catalogs_do_not_gain_locks_or_sqlite_side_files() -> Test {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("state #1 %3F");
        assert!(Store::listed_sessions(&root)?.is_empty());
        assert!(!root.exists());
        fs::create_dir(&root)?;
        assert!(Store::listed_sessions(&root)?.is_empty());
        assert!(!Store::is_locked(&root.join("missing.controller"))?);
        assert!(fs::read_dir(&root)?.next().is_none());

        let store = Store::open_in(&root, &Vault::default())?;
        let id = store.create_session()?;
        drop(store);
        let db = root.join("state.db");
        let before = fs::read(&db)?;
        assert_eq!(Store::listed_sessions(&root)?[0].id, id);
        assert!(fs::read(db)? == before);
        for name in ["state.db-shm", "state.db-wal", "state.db-journal"] {
            assert!(!root.join(name).try_exists()?);
        }
        assert!(!root.join("sessions").join(format!("{id}.lock")).exists());
        Ok(())
    }

    #[test]
    fn same_second_insertions_follow_creation_order_and_only_committed_updates() -> Test {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let store = Store::open_in(root, &Vault::default())?;
        let first = store.create_session()?;
        let second = store.create_session()?;
        store.db.execute(
            "UPDATE session SET created_at=unixepoch('2025-12-01 10:15:00')",
            [],
        )?;
        let tx = store.db.unchecked_transaction()?;
        tx.execute(
            "UPDATE session SET evaluation_split='holdout' WHERE id=?1",
            [&second],
        )?;
        let before = Store::listed_sessions(root)?;
        assert_eq!(before.len(), 2);
        assert_eq!(before[0].id, second);
        assert_eq!(before[1].id, first);
        tx.commit()?;
        assert_eq!(Store::listed_sessions(root)?, [before[1].clone()]);
        Ok(())
    }

    #[test]
    fn a_wal_without_shared_memory_never_falls_back_to_the_older_catalog() -> Test {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let vault = Vault::default();
        let store = Store::open_in(root, &vault)?;
        let session = store.create_session()?;
        drop(store);
        let stopped = root.join("interrupted");
        let journal = format!("sessions/{session}.log");
        fs::create_dir_all(stopped.join("sessions"))?;
        fs::copy(root.join("state.db"), stopped.join("state.db"))?;
        fs::copy(root.join(&journal), stopped.join(&journal))?;
        assert_eq!(Store::listed_sessions(&stopped)?.len(), 1);

        let store = Store::open_in(root, &vault)?;
        store
            .db
            .execute("UPDATE session SET evaluation_split='holdout'", [])?;
        fs::copy(root.join("state.db-wal"), stopped.join("state.db-wal"))?;
        assert!(Store::listed_sessions(&stopped).is_err());
        assert!(!stopped.join("state.db-shm").try_exists()?);
        Ok(())
    }

    #[test]
    fn listing_rejects_invalid_ids_and_never_upgrades_an_old_schema() -> Test {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let store = Store::open_in(root, &Vault::default())?;
        store
            .db
            .execute("INSERT INTO session(id) VALUES('invalid')", [])?;
        fs::write(root.join("sessions/invalid.log"), [])?;
        assert!(Store::listed_sessions(root).is_err());
        store
            .db
            .execute_batch("DELETE FROM session; PRAGMA user_version=1")?;
        assert!(Store::listed_sessions(root).is_err());
        let version: i64 = store
            .db
            .query_row("PRAGMA user_version", [], |r| r.get(0))?;
        assert_eq!(version, 1);
        Ok(())
    }

    #[test]
    fn listing_rejects_linked_catalogs_journals_and_locks() -> Test {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let store = Store::open_in(root, &Vault::default())?;
        let id = store.create_session()?;
        drop(store.control(&id)?);
        let sessions = root.join("sessions");
        let lock = sessions.join(format!("{id}.lock"));
        let alias = root.join("linked");
        for file in [
            root.join("state.db"),
            sessions.join(format!("{id}.log")),
            lock.clone(),
        ] {
            fs::hard_link(&file, &alias)?;
            assert!(Store::listed_sessions(root).is_err());
            if file == lock {
                assert!(Store::is_locked(&lock).is_err());
            }
            fs::remove_file(&alias)?;
        }
        let outside = root.join("outside");
        fs::write(&outside, "untouched")?;
        for name in ["state.db-wal", "state.db-shm", "state.db-journal"] {
            let sidecar = root.join(name);
            fs::hard_link(&outside, &sidecar)?;
            assert!(matches!(
                Store::listed_sessions(root),
                Err(StoreError::Corrupt)
            ));
            fs::remove_file(&sidecar)?;
        }
        assert_eq!(fs::read_to_string(&outside)?, "untouched");
        Ok(())
    }
}
