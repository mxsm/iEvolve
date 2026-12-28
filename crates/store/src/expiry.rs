//! Recovery history expires independently of the evidence and memory it produced.
use crate::{Store, StoreError, check_file, cipher, evidence::RETENTION_SECONDS, exclusive};
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

impl Store {
    pub(crate) fn expire_journals(&self) -> Result<(), StoreError> {
        // Opening the store owns the catalog lease. Detached controllers and
        // writers have separate locks and can still be active at this point.
        let now: i64 = self
            .db
            .query_row("SELECT unixepoch()", [], |row| row.get(0))?;
        let cutoff = now - RETENTION_SECONDS;
        let Ok(seconds) = u64::try_from(cutoff) else {
            return Ok(());
        };
        let before = UNIX_EPOCH + Duration::from_secs(seconds);
        let ids = self
            .db
            .prepare(
                "SELECT id FROM session WHERE erased=0 AND created_at<=?1 AND journal_since<=?1",
            )?
            .query_map([cutoff], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in ids {
            if !cipher::valid_id(&id) {
                return Err(StoreError::Corrupt);
            }
            match self.expire_idle(&id, before) {
                Ok(()) | Err(StoreError::Busy) => (),
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn expire_idle(&self, id: &str, cutoff: SystemTime) -> Result<(), StoreError> {
        let dir = self.root.join("sessions");
        let _controller = exclusive(&self.root.join(format!("{id}.controller")))?;
        let _writer = exclusive(&dir.join(format!("{id}.lock")))?;
        let log = dir.join(format!("{id}.log"));
        let pending = dir.join(format!("{id}.pending"));
        check_file(&pending)?;
        if !inactive(&log, cutoff)? || (pending.try_exists()? && !inactive(&pending, cutoff)?) {
            return Ok(());
        }
        check_file(&dir.join(format!("{id}.watch")))?;
        // Keep provenance rows for memory, evidence and held-out tasks. The
        // removal queue survives an interruption between commit and unlink.
        let tx = self.db.unchecked_transaction()?;
        tx.execute("INSERT INTO journal_removal(session) VALUES(?1)", [id])?;
        tx.execute("UPDATE session SET erased=1 WHERE id=?1", [id])?;
        tx.commit()?;
        Ok(())
    }
}

fn inactive(path: &Path, cutoff: SystemTime) -> Result<bool, StoreError> {
    check_file(path)?;
    Ok(fs::metadata(path)?.modified()? <= cutoff)
}
