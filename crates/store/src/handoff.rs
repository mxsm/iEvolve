//! Authenticated project-local handoffs. No task text in public receipts.
use crate::{Store, StoreError, check_file, cipher::valid_id};
use std::{fs, io::Write, path::PathBuf};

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
        let mut file = tempfile::NamedTempFile::new_in(&self.root)?;
        let sealed = self.cipher.seal(format!("handoff/{id}").as_bytes(), data)?;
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
