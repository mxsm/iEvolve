//! Authenticated project-local handoffs. No task text in public receipts.
use crate::{Store, StoreError, check_file, cipher::valid_id};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, StoreError>;

#[cfg(test)]
mod tests;

impl Store {
    fn handoff_path(&self, id: &str) -> Result<PathBuf> {
        if !valid_id(id) {
            return Err(StoreError::Missing);
        }
        let path = self.root.join(format!("agent-{id}.sealed"));
        check_file(&path)?;
        Ok(path)
    }

    /// A complete replacement is also the reservation for a continuation.
    /// Callers hold the exclusive catalog lock across read and reservation.
    pub fn write_handoff(&self, id: &str, data: &[u8]) -> Result<()> {
        let path = self.handoff_path(id)?;
        self.write_sidecar(&path, &format!("handoff/{id}"), data)
    }

    fn write_sidecar(&self, path: &Path, scope: &str, data: &[u8]) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(&self.root)?;
        let sealed = self.cipher.seal(scope.as_bytes(), data)?;
        file.write_all(&sealed)?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|err| err.error)?;
        #[cfg(unix)]
        fs::File::open(&self.root)?.sync_all()?;
        Ok(())
    }

    pub fn read_handoff(&self, id: &str) -> Result<Vec<u8>> {
        let path = self.handoff_path(id)?;
        if fs::metadata(&path)?.len() > 128 * 1024 * 1024 {
            return Err(StoreError::Corrupt);
        }
        self.cipher
            .open(format!("handoff/{id}").as_bytes(), &fs::read(path)?)
    }

    pub fn remove_handoff(&self, id: &str) -> Result<()> {
        fs::remove_file(self.handoff_path(id)?)?;
        Ok(())
    }
}

fn publication_path(root: &Path, id: &str) -> Result<PathBuf> {
    if !valid_id(id) {
        return Err(StoreError::Missing);
    }
    let path = root.join(format!("agent-{id}.publication"));
    check_file(&path)?;
    Ok(path)
}

fn read_publication(
    root: &Path,
    id: &str,
    cipher: &crate::cipher::Cipher,
) -> Result<Option<Vec<u8>>> {
    let path = publication_path(root, id)?;
    let Some(file) = crate::consent::checked_file(&path, false).map_err(|_| StoreError::Corrupt)?
    else {
        return Ok(None);
    };
    let limit = 32 * 1024 * 1024;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(StoreError::Corrupt);
    }
    cipher
        .open(format!("publication/v1/{id}").as_bytes(), &bytes)
        .map(Some)
}

impl Store {
    /// Replace the external run's sealed progress under the project writer lock.
    pub fn write_publication(&self, id: &str, data: &[u8]) -> Result<()> {
        let path = publication_path(&self.root, id)?;
        if data.len() > 31 * 1024 * 1024 {
            return Err(StoreError::Corrupt);
        }
        self.write_sidecar(&path, &format!("publication/v1/{id}"), data)
    }

    pub fn read_publication(&self, id: &str) -> Result<Option<Vec<u8>>> {
        read_publication(&self.root, id, &self.cipher)
    }

    /// Desktop observers may see an earlier complete version during a write.
    pub fn observed_publication(
        root: &Path,
        vault: &dyn crate::credentials::Credentials,
        session: &str,
        id: &str,
    ) -> Result<Option<Vec<u8>>> {
        read_publication(
            root,
            id,
            &crate::watch::session_cipher(root, vault, session)?,
        )
    }

    pub fn remove_publication(&self, id: &str) -> Result<()> {
        let path = publication_path(&self.root, id)?;
        if path.try_exists()? {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}
