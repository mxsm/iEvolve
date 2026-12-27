//! Evaluation reads must not perform store startup, maintenance or memory bookkeeping.
use crate::{
    Cipher, Exclusive, Store, StoreError, blob, check_dir, check_file, consent,
    credentials::Credentials,
    database,
    memory::{Audience, Entry, Recall},
};
use std::{fs::TryLockError, path::Path};

pub struct Inputs {
    pub entry: super::Entry,
    pub task: Vec<u8>,
    pub version: crate::packs::Version,
    pub pack: Vec<u8>,
}

/// Authenticate both payloads under one read lock. The runtime checks their formats.
pub fn evaluation_inputs(
    root: &Path,
    vault: &dyn Credentials,
    task: i64,
    pack: &str,
    version: u32,
) -> Result<Inputs, StoreError> {
    let reader = MemoryReader::open(root, vault)?;
    reader.with_pack(reader.store.evaluation(task)?, pack, version)
}

/// Authenticate a practice task and the selected pack under one read lock.
pub fn practice_inputs(
    root: &Path,
    vault: &dyn Credentials,
    task: i64,
    pack: &str,
    version: u32,
) -> Result<Inputs, StoreError> {
    let reader = MemoryReader::open(root, vault)?;
    reader.with_pack(reader.store.practice_input(task)?, pack, version)
}

/// Fetch a historical run by ID or the latest one for the newest version.
/// One read-only transaction pins the version and the encrypted receipts.
/// An absent or withdrawn result must never select an older comparison.
pub fn comparison(
    root: &Path,
    vault: &dyn Credentials,
    pack: &str,
    id: Option<i64>,
) -> Result<(crate::packs::Version, super::runs::Saved), StoreError> {
    let reader = MemoryReader::open(root, vault)?;
    let store = &reader.store;
    if let Some(id) = id {
        let saved = store.evaluation_run(id)?;
        if saved.pack != pack {
            return Err(StoreError::InvalidEvaluation);
        }
        let version = store
            .pack_version(pack, saved.version)?
            .ok_or(StoreError::InvalidPack)?;
        return Ok((version, saved));
    }
    let version = store
        .pack_versions()?
        .into_iter()
        .find(|v| v.id == pack)
        .ok_or(StoreError::InvalidPack)?;
    let saved = store
        .latest_evaluation_run(pack, version.version)?
        .ok_or(StoreError::InvalidEvaluation)?;
    Ok((version, saved))
}

/// Exposes only the normal start-of-task search and per-entry visibility check.
pub struct MemoryReader {
    store: Store,
    identity: String,
}

impl MemoryReader {
    fn with_pack(
        &self,
        (entry, task): (super::Entry, Vec<u8>),
        pack: &str,
        version: u32,
    ) -> Result<Inputs, StoreError> {
        let version = self
            .store
            .pack_version(pack, version)?
            .ok_or(StoreError::InvalidPack)?;
        let pack = self.store.read_blob(&version.content_sha)?;
        Ok(Inputs {
            entry,
            task,
            version,
            pack,
        })
    }

    pub fn open(root: &Path, vault: &dyn Credentials) -> Result<Self, StoreError> {
        check_dir(root)?;
        // A dispatch can race another read. Never create the lock or wait
        // for a writer while deciding whether sending the request is safe.
        let lock = consent::checked_file(&root.join("store.lock"), false)
            .map_err(|_| StoreError::Corrupt)?
            .ok_or(StoreError::Missing)?;
        lock.try_lock_shared().map_err(|e| match e {
            TryLockError::WouldBlock => StoreError::Busy,
            TryLockError::Error(e) => StoreError::Io(e),
        })?;
        let lock = Exclusive(lock);
        let path = root.join("state.db");
        check_file(&path)?;
        let db = database::read_only(&path)?;
        let key: String = db.query_row("SELECT id FROM store_key WHERE singleton=1", [], |r| {
            r.get(0)
        })?;
        let cipher = Cipher::existing(&key, vault)?;
        let root = root.canonicalize()?;
        let identity = blob::digest(
            &[
                b"evaluation-memory/v1/".as_slice(),
                key.as_bytes(),
                root.as_os_str().as_encoded_bytes(),
            ]
            .concat(),
        );
        Ok(Self {
            store: Store {
                root,
                db,
                cipher,
                _lock: lock,
            },
            identity,
        })
    }

    /// Binds a selection to its original project and catalog without exposing their paths.
    pub fn identity(&self) -> &str {
        &self.identity
    }

    pub fn recall(&self, goal: &str, audience: Audience) -> Result<Vec<Entry>, StoreError> {
        self.store.recall(goal, audience, Recall::Start, &[])
    }

    pub fn usable(&self, id: i64, audience: Audience) -> Result<Option<Entry>, StoreError> {
        self.store.usable_memory(id, audience)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{memory::Draft, tests::Vault};
    use std::fs;

    #[test]
    fn evaluation_inputs_authenticate_the_selected_task_and_pack_without_writes()
    -> Result<(), StoreError> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let vault = Vault::default();
        let store = Store::open_in(root, &vault)?;
        let entry = store.save_evaluation(
            crate::eval::Split::Holdout,
            crate::eval::Class::Positive,
            &blob::digest(b"source"),
            &blob::digest(b"change"),
            b"task",
        )?;
        let version = store.save_pack(crate::packs::Draft {
            id: "compat",
            version: 1,
            title: "Compatibility",
            bytes: b"pack",
            offer_id: None,
        })?;
        drop(store);
        let path = root.join("state.db");
        let before = fs::read(&path)?;
        let read = || evaluation_inputs(root, &vault, entry.id, "compat", 1);
        let inputs = read()?;
        assert_eq!(inputs.entry, entry);
        assert_eq!(inputs.version, version);
        assert_eq!(inputs.task, b"task");
        assert_eq!(inputs.pack, b"pack");
        assert!(evaluation_inputs(root, &vault, entry.id, "compat", 2).is_err());
        assert!(fs::read(path)? == before);
        fs::write(root.join("blobs").join(version.content_sha), b"changed")?;
        assert!(matches!(read(), Err(StoreError::Corrupt)));
        Ok(())
    }

    #[test]
    fn evaluation_memory_reads_do_not_expire_evidence_or_record_usage() -> Result<(), StoreError> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let vault = Vault::default();
        assert!(MemoryReader::open(root, &vault).is_err());
        assert!(fs::read_dir(root)?.next().is_none());
        let store = Store::open_in(root, &vault)?;
        store.set_collection(true)?;
        store.db.execute(
            "INSERT INTO evidence(session,sequence,collected_at,kind,source,body)
             VALUES(?1,1,0,'goal','user','expired but untouched')",
            [store.create_session()?],
        )?;
        let id = store.remember(
            Draft {
                topic: "Compatibility".into(),
                text: "Keep the old format.".into(),
                scope: "parser".into(),
                cues: vec!["readV1".into()],
            },
            &"".into(),
        )?;
        let expected = store.recall("readV1", Audience::Local, Recall::Start, &[])?;
        assert_eq!(expected.len(), 1);
        drop(store);
        let path = root.join("state.db");
        let before = fs::read(&path)?;
        let reader = MemoryReader::open(root, &vault)?;
        let other = MemoryReader::open(root, &vault)?;
        assert_eq!(reader.identity(), other.identity());
        assert!(matches!(
            Store::open_in(root, &vault),
            Err(StoreError::Busy)
        ));
        drop(other);
        assert_eq!(reader.recall("readV1", Audience::Local)?, expected);
        assert_eq!(
            reader.usable(id, Audience::Local)?.as_ref(),
            expected.first()
        );
        assert!(reader.usable(id, Audience::Cloud)?.is_none());
        assert!(reader.recall("readV1", Audience::Cloud)?.is_empty());
        assert!(!reader.identity().is_empty());
        drop(reader);
        assert!(fs::read(path)? == before);
        Ok(())
    }
}
