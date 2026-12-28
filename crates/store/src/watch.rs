//! Readers never open SQLite. Even a read-only SQLite connection may create
//! WAL side files. Instead the controller publishes a vault identifier bound
//! to this session by a sealed empty payload. No key bytes are persisted.
use super::{
    Cipher, Connection, Credentials, Store, StoreError, check_dir, check_file, cipher, journal,
};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
};

const ID_LEN: usize = 32;
const MARKER_LEN: usize = ID_LEN + 24 + 16;

fn context(dir: &Path, session: &str, key: &str) -> Result<Vec<u8>, StoreError> {
    // Copying both the log and its marker into another project must not
    // authorize that project to read the source session via a shared vault.
    Ok([
        b"ievolve/watch/v1\0".as_slice(),
        session.as_bytes(),
        key.as_bytes(),
        dir.canonicalize()?.as_os_str().as_encoded_bytes(),
    ]
    .concat())
}

fn open(path: &Path) -> Result<File, StoreError> {
    check_file(path)?;
    match File::open(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Err(StoreError::Missing),
        result => Ok(result?),
    }
}

fn marker(path: &Path) -> Result<[u8; MARKER_LEN], StoreError> {
    let mut bytes = [0; MARKER_LEN];
    let mut file = open(path)?;
    if file.metadata()?.len() != MARKER_LEN as u64 {
        return Err(StoreError::Corrupt);
    }
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

pub(super) fn verified(dir: &Path, id: &str, cipher: &Cipher) -> Result<bool, StoreError> {
    let bytes = match marker(&dir.join(format!("{id}.watch"))) {
        Ok(bytes) => bytes,
        Err(StoreError::Missing) => return Ok(false),
        Err(e) => return Err(e),
    };
    let key = std::str::from_utf8(&bytes[..ID_LEN]).map_err(|_| StoreError::Corrupt)?;
    cipher.open(&context(dir, id, key)?, &bytes[ID_LEN..])?;
    Ok(true)
}

pub(super) fn publish(
    dir: &Path,
    db: &Connection,
    id: &str,
    cipher: &Cipher,
) -> Result<(), StoreError> {
    let path = dir.join(format!("{id}.watch"));
    let key: String = db.query_row("SELECT id FROM store_key WHERE singleton=1", [], |row| {
        row.get(0)
    })?;
    if !cipher::valid_id(&key) {
        return Err(StoreError::Corrupt);
    }
    let context = context(dir, id, &key)?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".journal-")
        .rand_bytes(16)
        .tempfile_in(dir)?;
    tmp.write_all(key.as_bytes())?;
    tmp.write_all(&cipher.seal(&context, &[])?)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path).map_err(|e| e.error)?;
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok(())
}

pub(super) fn session_cipher(
    root: &Path,
    vault: &dyn Credentials,
    id: &str,
) -> Result<Cipher, StoreError> {
    if !cipher::valid_id(id) {
        return Err(StoreError::Missing);
    }
    let dir = root.join("sessions");
    for path in [root, &dir] {
        match check_dir(path) {
            Err(StoreError::Io(e)) if e.kind() == io::ErrorKind::NotFound => {
                return Err(StoreError::Missing);
            }
            result => result?,
        }
    }
    let bytes = marker(&dir.join(format!("{id}.watch")))?;
    let key = std::str::from_utf8(&bytes[..ID_LEN]).map_err(|_| StoreError::Corrupt)?;
    let cipher = Cipher::existing(key, vault)?;
    cipher.open(&context(&dir, id, key)?, &bytes[ID_LEN..])?;
    Ok(cipher)
}

impl Store {
    /// Return the authenticated prefix visible at open time. A torn final
    /// frame belongs to the writer and must never be repaired by a watcher.
    pub fn observe(
        root: &Path,
        vault: &dyn Credentials,
        id: &str,
    ) -> Result<Vec<Vec<u8>>, StoreError> {
        let cipher = session_cipher(root, vault, id)?;
        let dir = root.join("sessions");
        let file = open(&dir.join(format!("{id}.log")))?;
        journal::Journal::observe(file, &cipher, id)
    }
}
