//! Encrypted evaluation schedules and receipts. Attempts are charged before dispatch.
use super::Split;
use crate::{
    Cipher, Exclusive, Store, StoreError, check_dir, check_file, consent, credentials::Credentials,
    database,
};
use rusqlite::OptionalExtension;
use std::{collections::BTreeSet, fs::TryLockError, path::Path};

#[cfg(test)]
mod tests;

const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(PartialEq, Eq)]
pub struct Saved {
    pub pack: String,
    pub version: u32,
    pub content_sha: String,
    pub id: i64,
    pub revision: i64,
    pub created_at: i64,
    pub body: Vec<u8>,
}

fn lock(root: &Path, name: &str, create: bool) -> Result<Exclusive, StoreError> {
    check_dir(root)?;
    let file = consent::checked_file(&root.join(name), create)
        .map_err(|_| StoreError::Corrupt)?
        .ok_or(StoreError::Missing)?;
    file.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => StoreError::Busy,
        TryLockError::Error(error) => StoreError::Io(error),
    })?;
    Ok(Exclusive(file))
}

/// Upgrade an existing catalog without creating keys, expiring evidence,
/// reclaiming blobs or otherwise performing ordinary session maintenance.
pub fn catalog(root: &Path, vault: &dyn Credentials) -> Result<Store, StoreError> {
    let lock = lock(root, "store.lock", false)?;
    let path = root.join("state.db");
    check_file(&path)?;
    let db = database::existing(&path)?;
    let key: String = db.query_row("SELECT id FROM store_key WHERE singleton=1", [], |r| {
        r.get(0)
    })?;
    let cipher = Cipher::existing(&key, vault)?;
    let store = Store {
        root: root.to_owned(),
        db,
        cipher,
        _lock: lock,
    };
    store.import_pack_decisions()?;
    Ok(store)
}

/// Hold only this independent OS lock across dispatch. A process exit releases it.
pub fn lease(root: &Path) -> Result<impl Send + use<>, StoreError> {
    lock(root, "evaluation.lock", true)
}

#[derive(serde::Serialize)]
struct Run {
    id: i64,
    revision: i64,
    created_at: i64,
    pack: String,
    version: u32,
    hash: String,
    tasks: BTreeSet<i64>,
}

impl Run {
    fn context(&self) -> Result<Vec<u8>, StoreError> {
        serde_json::to_vec(&("evaluation-run/v1", self)).map_err(|_| StoreError::Corrupt)
    }

    fn saved(self, body: Vec<u8>) -> Saved {
        Saved {
            pack: self.pack,
            version: self.version,
            content_sha: self.hash,
            id: self.id,
            revision: self.revision,
            created_at: self.created_at,
            body,
        }
    }
}

fn validate(body: &[u8]) -> Result<(), StoreError> {
    if !(1..=MAX_BYTES).contains(&body.len()) {
        return Err(StoreError::InvalidEvaluation);
    }
    Ok(())
}

impl Store {
    /// Count all allocations for this live holdout's family across pack versions.
    /// This does not open the task payload or reserve a comparison.
    pub fn evaluation_uses(&self, pack: &str, task: i64) -> Result<u32, StoreError> {
        Ok(self.evaluation_usage(pack, task)?.1)
    }

    fn evaluation_usage(&self, pack: &str, task: i64) -> Result<(String, u32), StoreError> {
        self.db
            .query_row(
                "SELECT t.change_sha,coalesce(sum(u.uses),0) FROM evaluation t
                 JOIN evaluation_family f ON f.digest=t.change_sha
                 JOIN evaluation_family m ON m.family=f.family
                 LEFT JOIN evaluation_usage u ON u.digest=m.digest AND u.pack_id=?1
                 WHERE t.id=?2 AND t.split='holdout' GROUP BY t.id",
                (pack, task),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or(StoreError::InvalidEvaluation)
    }

    /// Each allocation covers every arm being compared for a task. A retry
    /// consumes another allocation even if the process dies after committing.
    /// Check the limit inside the caller's transaction, including earlier tasks.
    fn allocate(&self, pack: &str, task: i64) -> Result<(), StoreError> {
        let (digest, uses) = self.evaluation_usage(pack, task)?;
        if uses >= 3 || self.evaluation(task)?.0.split != Split::Holdout {
            return Err(StoreError::InvalidEvaluation);
        }
        let count = self.db.execute(
            "INSERT INTO evaluation_usage(pack_id,digest,uses) VALUES(?1,?2,1)
             ON CONFLICT(pack_id,digest) DO UPDATE SET uses=uses+1",
            (pack, digest),
        )?;
        if count != 1 {
            return Err(StoreError::InvalidEvaluation);
        }
        Ok(())
    }

    pub fn new_evaluation_run(
        &self,
        pack: &str,
        version: u32,
        hash: &str,
        tasks: &[i64],
        body: &[u8],
    ) -> Result<Saved, StoreError> {
        validate(body)?;
        let unique: BTreeSet<_> = tasks.iter().copied().collect();
        if unique.is_empty() || unique.len() != tasks.len() {
            return Err(StoreError::InvalidEvaluation);
        }
        let tx = self.db.unchecked_transaction()?;
        let bundle = self
            .pack_version(pack, version)?
            .filter(|v| v.content_sha == hash)
            .ok_or(StoreError::InvalidPack)?;
        self.read_blob(hash)?;
        for &id in tasks {
            self.allocate(pack, id)?;
        }
        let run = tx.query_row(
            "INSERT INTO evaluation_run(pack_id,version,content_sha) VALUES(?1,?2,?3)
             RETURNING id,revision,created_at",
            (pack, version, hash),
            |row| {
                Ok(Run {
                    id: row.get(0)?,
                    revision: row.get(1)?,
                    created_at: row.get(2)?,
                    pack: bundle.id,
                    version,
                    hash: bundle.content_sha,
                    tasks: unique,
                })
            },
        )?;
        for &id in tasks {
            tx.execute(
                "INSERT INTO evaluation_run_task(run,task) VALUES(?1,?2)",
                (run.id, id),
            )?;
        }
        let saved = self.write_run(run, 1, body)?;
        tx.commit()?;
        Ok(saved)
    }

    fn write_run(&self, run: Run, expected: i64, body: &[u8]) -> Result<Saved, StoreError> {
        let sealed = self.cipher.seal(&run.context()?, body)?;
        if self.db.execute(
            "UPDATE evaluation_run SET revision=?1,sealed=?2 WHERE id=?3 AND revision=?4",
            (run.revision, sealed, run.id, expected),
        )? != 1
        {
            return Err(StoreError::InvalidEvaluation);
        }
        Ok(run.saved(body.to_vec()))
    }

    fn read_run(&self, id: i64) -> Result<(Run, Vec<u8>), StoreError> {
        let mut query = self.db.prepare(
            "SELECT revision,created_at,pack_id,version,content_sha,sealed
             FROM evaluation_run WHERE id=?1 AND sealed IS NOT NULL",
        )?;
        let mut rows = query.query([id])?;
        let row = rows.next()?.ok_or(StoreError::InvalidEvaluation)?;
        let sealed = row.get_ref(5)?.as_blob().map_err(|_| StoreError::Corrupt)?;
        // The project cipher adds a 24-byte nonce and 16-byte tag.
        if !(41..=MAX_BYTES + 40).contains(&sealed.len()) {
            return Err(StoreError::Corrupt);
        }
        let tasks = self
            .db
            .prepare(
                "SELECT task FROM evaluation_run_task m JOIN evaluation t ON t.id=m.task
                 WHERE run=?1 AND t.split='holdout'",
            )?
            .query_map([id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let run = Run {
            id,
            revision: row.get(0)?,
            created_at: row.get(1)?,
            pack: row.get(2)?,
            version: row.get(3)?,
            hash: row.get(4)?,
            tasks,
        };
        let body = self.cipher.open(&run.context()?, sealed)?;
        Ok((run, body))
    }

    pub fn evaluation_run(&self, id: i64) -> Result<Saved, StoreError> {
        let (run, body) = self.read_run(id)?;
        Ok(run.saved(body))
    }

    pub fn latest_evaluation_run(
        &self,
        pack: &str,
        version: u32,
    ) -> Result<Option<Saved>, StoreError> {
        let id = self
            .db
            .query_row(
                "SELECT id FROM evaluation_run WHERE id=(
                     SELECT max(id) FROM evaluation_run WHERE pack_id=?1 AND version=?2
                 ) AND sealed IS NOT NULL",
                (pack, version),
                |row| row.get(0),
            )
            .optional()?;
        id.map(|id| self.evaluation_run(id)).transpose()
    }

    /// The original members never change. Check the authenticated revision
    /// and reserve the requested retries in the same transaction as the write.
    pub fn update_evaluation_run(
        &self,
        id: i64,
        revision: i64,
        body: &[u8],
        retry_tasks: &[i64],
    ) -> Result<Saved, StoreError> {
        validate(body)?;
        let tx = self.db.unchecked_transaction()?;
        let (mut run, _) = self.read_run(id)?;
        let retries: BTreeSet<_> = retry_tasks.iter().copied().collect();
        if run.revision != revision || !retries.is_subset(&run.tasks) {
            return Err(StoreError::InvalidEvaluation);
        }
        if !retries.is_empty() {
            self.read_blob(&run.hash)?;
        }
        for task in retries {
            self.allocate(&run.pack, task)?;
        }
        run.revision = revision
            .checked_add(1)
            .ok_or(StoreError::InvalidEvaluation)?;
        let saved = self.write_run(run, revision, body)?;
        tx.commit()?;
        Ok(saved)
    }
}
