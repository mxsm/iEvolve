use std::{
    fs,
    io::{self, Write},
    path::Path,
};

use rusqlite::Connection;
use sha2::{Digest, Sha256};

use crate::{Store, StoreError, consent::is_link};

const PENDING_PREFIX: &str = ".ievolve-blob-";
const RANDOM_LEN: usize = 16;

pub(crate) fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(crate) fn valid_hash(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn registered(db: &Connection, hash: &str) -> Result<bool, StoreError> {
    Ok(db
        .prepare_cached("SELECT 1 FROM blob WHERE hash = ?1")?
        .exists([hash])?)
}

fn check_dir(dir: &Path) -> Result<(), StoreError> {
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() || is_link(&meta) {
        return Err(StoreError::Corrupt);
    }
    Ok(())
}

fn pending_file(dir: &Path) -> io::Result<tempfile::NamedTempFile> {
    tempfile::Builder::new()
        .prefix(PENDING_PREFIX)
        .rand_bytes(RANDOM_LEN)
        .tempfile_in(dir)
}

/// Called at startup with the store lock held. Leave unrelated names,
/// subdirectories and links alone.
pub(crate) fn cleanup(dir: &Path, db: &Connection) -> Result<(), StoreError> {
    cleanup_files(dir, |name| registered(db, name))
}

pub(crate) fn cleanup_files(
    dir: &Path,
    mut keep: impl FnMut(&str) -> Result<bool, StoreError>,
) -> Result<(), StoreError> {
    check_dir(dir)?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let partial = name.strip_prefix(PENDING_PREFIX).is_some_and(|suffix| {
            suffix.len() == RANDOM_LEN && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
        });
        if partial || (valid_hash(name) && !keep(name)?) {
            let meta = entry.metadata()?;
            if meta.is_file() && !is_link(&meta) {
                fs::remove_file(entry.path())?;
            }
        }
    }
    Ok(())
}

impl Store {
    /// Store one encrypted copy per plaintext SHA-256 digest.
    pub fn put_blob(&self, bytes: &[u8]) -> Result<String, StoreError> {
        let hash = digest(bytes);
        let dir = self.root.join("blobs");
        let known = registered(&self.db, &hash)?;
        self.write_sealed(&dir, &hash, bytes, known)?;
        if !known {
            self.db
                .execute("INSERT INTO blob(hash) VALUES(?1)", [&hash])?;
        }
        Ok(hash)
    }

    pub(crate) fn write_sealed(
        &self,
        dir: &Path,
        hash: &str,
        bytes: &[u8],
        known: bool,
    ) -> Result<(), StoreError> {
        check_dir(dir)?;
        let path = dir.join(hash);
        match self.verified_bytes(&path, hash) {
            // A failed insert can leave a complete, unregistered blob until restart.
            Ok(_) => {}
            Err(StoreError::Io(e)) if !known && e.kind() == io::ErrorKind::NotFound => {
                let mut tmp = pending_file(dir)?;
                tmp.write_all(&self.cipher.seal(hash.as_bytes(), bytes)?)?;
                tmp.as_file().sync_all()?;
                tmp.persist_noclobber(&path).map_err(|err| err.error)?;
            }
            Err(error) => return Err(error),
        }
        #[cfg(unix)]
        if !known {
            fs::File::open(dir)?.sync_all()?;
        }
        Ok(())
    }

    pub fn read_blob(&self, hash: &str) -> Result<Vec<u8>, StoreError> {
        if !valid_hash(hash) || !registered(&self.db, hash)? {
            return Err(StoreError::Corrupt);
        }
        let dir = self.root.join("blobs");
        check_dir(&dir)?;
        self.verified_bytes(&dir.join(hash), hash)
    }

    pub(crate) fn verified_bytes(&self, path: &Path, hash: &str) -> Result<Vec<u8>, StoreError> {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file() || is_link(&meta) {
            return Err(StoreError::Corrupt);
        }
        let bytes = self.cipher.open(hash.as_bytes(), &fs::read(path)?)?;
        if digest(&bytes) != hash {
            return Err(StoreError::Corrupt);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Vault;

    #[test]
    fn cleanup_removes_only_files_owned_by_the_blob_store() -> Result<(), StoreError> {
        let dir = tempfile::tempdir()?;
        let db = Connection::open_in_memory()?;
        db.execute("CREATE TABLE blob(hash TEXT PRIMARY KEY NOT NULL)", [])?;
        let mut pending = pending_file(dir.path())?;
        pending.write_all(b"partial")?;
        let (file, partial) = pending.keep().map_err(|err| err.error)?;
        drop(file);
        let unrelated = dir.path().join(".ievolve-blob-not-a-blob");
        fs::write(&unrelated, b"preserve")?;
        let directory = dir.path().join("a".repeat(64));
        fs::create_dir(&directory)?;
        cleanup(dir.path(), &db)?;
        assert!(!partial.try_exists()?);
        assert_eq!(fs::read(unrelated)?, b"preserve");
        assert!(directory.is_dir());
        Ok(())
    }

    #[test]
    fn encrypts_once_and_verifies_the_plaintext_hash() -> Result<(), StoreError> {
        let root = tempfile::tempdir()?;
        let vault = Vault::default();
        let store = Store::open_in(root.path(), &vault)?;
        let data = b"private fixture with binary data\0\xff";
        let hash = store.put_blob(data)?;
        assert_eq!(hash, hex::encode(Sha256::digest(data)));
        let path = root.path().join("blobs").join(&hash);
        let sealed = fs::read(&path)?;
        assert!(!sealed.windows(data.len()).any(|w| w == data));
        assert_eq!(store.put_blob(data)?, hash);
        assert_eq!(fs::read(&path)?, sealed);
        drop(store);

        let store = Store::open_in(root.path(), &vault)?;
        assert_eq!(store.read_blob(&hash)?, data);
        // Valid ciphertext for this context, but a different plaintext digest.
        fs::write(&path, store.cipher.seal(hash.as_bytes(), b"incorrect")?)?;
        assert!(matches!(store.read_blob(&hash), Err(StoreError::Corrupt)));
        assert!(matches!(store.put_blob(data), Err(StoreError::Corrupt)));
        Ok(())
    }

    #[test]
    fn failed_insert_leaves_only_an_unreadable_orphan_until_restart() -> Result<(), StoreError> {
        let root = tempfile::tempdir()?;
        let vault = Vault::default();
        let store = Store::open_in(root.path(), &vault)?;
        let keep = store.put_blob(b"live")?;
        let dir = root.path().join("blobs");
        store.db.execute_batch(
            "CREATE TEMP TRIGGER fail_blob BEFORE INSERT ON blob
             BEGIN SELECT RAISE(ABORT, 'simulated interruption'); END;",
        )?;
        let orphan = hex::encode(Sha256::digest(b"orphan"));
        assert!(matches!(store.put_blob(b"orphan"), Err(StoreError::Sql(_))));
        assert!(dir.join(&orphan).is_file());
        assert!(store.read_blob(&orphan).is_err());
        drop(store);

        let store = Store::open_in(root.path(), &vault)?;
        assert_eq!(store.read_blob(&keep)?, b"live");
        assert!(!dir.join(&orphan).try_exists()?);
        Ok(())
    }

    #[test]
    fn rejects_invalid_names_before_opening_a_path() -> Result<(), StoreError> {
        let root = tempfile::tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        for name in ["../other", &"F".repeat(64), &"g".repeat(64)] {
            assert!(!valid_hash(name));
            assert!(matches!(store.read_blob(name), Err(StoreError::Corrupt)));
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_does_not_follow_a_redirected_blob_directory() -> Result<(), StoreError> {
        let root = tempfile::tempdir()?;
        let db = Connection::open_in_memory()?;
        db.execute("CREATE TABLE blob(hash TEXT PRIMARY KEY NOT NULL)", [])?;
        let other = root.path().join("other");
        fs::create_dir(&other)?;
        let file = other.join("b".repeat(64));
        fs::write(&file, b"keep")?;
        let link = root.path().join("blobs");
        std::os::unix::fs::symlink(&other, &link)?;
        assert!(cleanup(&link, &db).is_err());
        assert!(file.is_file());
        Ok(())
    }
}
