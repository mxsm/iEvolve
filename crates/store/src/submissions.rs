//! Pending controller messages are independent of observations and model input.
use crate::{Store, StoreError, credentials::Credentials};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::Path,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Submission {
    pub text: String,
    pub pasted: bool,
}

impl From<&str> for Submission {
    fn from(text: &str) -> Self {
        Self {
            text: text.into(),
            pasted: false,
        }
    }
}

type QueueResult<T> = Result<T, StoreError>;
const MAX_SIZE: u64 = 1024 * 1024;

fn check(root: &Path, id: &str) -> QueueResult<()> {
    if !crate::cipher::valid_id(id) || !Store::listed_sessions(root)?.iter().any(|s| s.id == id) {
        return Err(StoreError::Missing);
    }
    Ok(())
}

fn scope(id: &str) -> String {
    format!("ievolve/pending/v1/{id}")
}

impl Store {
    /// The session's observer marker authenticates both its project and vault.
    /// No SQLite write lock or journal writer is needed while a turn runs.
    pub fn queued_submissions(
        root: &Path,
        vault: &dyn Credentials,
        id: &str,
    ) -> QueueResult<Vec<Submission>> {
        Ok(Self::pending_snapshot(root, vault, id)?.0)
    }

    pub fn pending_snapshot(
        root: &Path,
        vault: &dyn Credentials,
        id: &str,
    ) -> QueueResult<(Vec<Submission>, Option<String>)> {
        check(root, id)?;
        let dir = root.join("sessions");
        let path = dir.join(format!("{id}.pending"));
        let Some(file) =
            crate::consent::checked_file(&path, false).map_err(|_| StoreError::Corrupt)?
        else {
            return Ok((vec![], None));
        };
        let mut bytes = Vec::new();
        file.take(MAX_SIZE + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_SIZE {
            return Err(StoreError::Corrupt);
        }
        let cipher = crate::watch::session_cipher(root, vault, id)?;
        let clear = cipher.open(scope(id).as_bytes(), &bytes)?;
        let messages = serde_json::from_slice(&clear).map_err(|_| StoreError::Corrupt)?;
        check(root, id)?;
        Ok((messages, Some(crate::blob::digest(&bytes))))
    }

    /// Replace one session's FIFO under the runtime controller lease.
    pub fn save_pending(
        root: &Path,
        vault: &dyn Credentials,
        id: &str,
        messages: &[Submission],
    ) -> QueueResult<()> {
        check(root, id)?;
        let dir = root.join("sessions");
        let path = dir.join(format!("{id}.pending"));
        let cipher = crate::watch::session_cipher(root, vault, id)?;
        let data = serde_json::to_vec(messages).map_err(|_| StoreError::Corrupt)?;
        let bytes = cipher.seal(scope(id).as_bytes(), &data)?;
        if bytes.len() as u64 > MAX_SIZE {
            return Err(StoreError::Corrupt);
        }
        crate::check_file(&path)?;
        let mut tmp = tempfile::Builder::new()
            .prefix(".pending-")
            .rand_bytes(16)
            .tempfile_in(&dir)?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist(path).map_err(|e| e.error)?;
        #[cfg(unix)]
        std::fs::File::open(dir)?.sync_all()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Vault;

    #[test]
    fn pending_messages_follow_the_session_but_never_enter_history_or_another_project()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let vault = Vault::default();
        let store = Store::open_in(root, &vault)?;
        let a = store.create_session()?;
        let b = store.create_session()?;
        let pending = [
            Submission {
                text: "outside message".into(),
                pasted: true,
            },
            Submission::from("another"),
        ];
        let mut journal = store.control(&a)?;
        journal.append(b"old event")?;
        Store::save_pending(root, &vault, &a, &pending)?;
        assert_eq!(Store::observe(root, &vault, &a)?, [b"old event".to_vec()]);
        drop(journal);
        assert_eq!(Store::queued_submissions(root, &vault, &a)?, pending);
        assert!(Store::queued_submissions(root, &vault, &b)?.is_empty());
        let bytes = std::fs::read(root.join(format!("sessions/{a}.pending")))?;
        assert!(!String::from_utf8_lossy(&bytes).contains("outside message"));
        std::fs::write(root.join(format!("sessions/{b}.pending")), &bytes)?;
        assert!(Store::queued_submissions(root, &vault, &b).is_err());
        assert!(Store::save_pending(root, &vault, "../other", &pending).is_err());
        let other = tempfile::tempdir()?;
        let second = Store::open_in(other.path(), &vault)?;
        let id = second.create_session()?;
        std::fs::write(other.path().join(format!("sessions/{id}.pending")), &bytes)?;
        assert!(Store::queued_submissions(other.path(), &vault, &id).is_err());
        let db = Store::open_in(root, &vault)?;
        db.db
            .execute("UPDATE session SET erased=1 WHERE id=?1", [&a])?;
        assert!(Store::queued_submissions(root, &vault, &a).is_err());
        assert!(Store::save_pending(root, &vault, &a, &[]).is_err());
        Ok(())
    }
}
