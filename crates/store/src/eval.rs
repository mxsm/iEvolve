//! Project-local evaluation tasks. Listing and history exclusion never open task content.
pub use crate::holdout::commit_key;
use crate::{Store, StoreError, blob::valid_hash};
use rusqlite::{OptionalExtension, Row};
use serde::{Deserialize, Serialize};

mod memory;
pub mod runs;
pub use memory::{Inputs, MemoryReader, comparison, evaluation_inputs, practice_inputs};

#[cfg(test)]
mod tests;

const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Split {
    Practice,
    Holdout,
}

impl Split {
    fn name(self) -> &'static str {
        match self {
            Self::Practice => "practice",
            Self::Holdout => "holdout",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Positive,
    Negative,
    Regression,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub id: i64,
    pub split: Split,
    pub class: Class,
    pub created_at: i64,
}

fn entry(row: &Row<'_>) -> rusqlite::Result<Entry> {
    Ok(Entry {
        id: row.get(0)?,
        split: match row.get::<_, String>(1)?.as_str() {
            "practice" => Split::Practice,
            "holdout" => Split::Holdout,
            _ => return Err(rusqlite::Error::InvalidQuery),
        },
        class: match row.get::<_, String>(2)?.as_str() {
            "positive" => Class::Positive,
            "negative" => Class::Negative,
            "regression" => Class::Regression,
            _ => return Err(rusqlite::Error::InvalidQuery),
        },
        created_at: row.get(3)?,
    })
}

impl Entry {
    fn context(&self, source: &str, change: &str) -> Result<Vec<u8>, StoreError> {
        serde_json::to_vec(&("evaluation/v1", self, source, change))
            .map_err(|_| StoreError::Corrupt)
    }
}

impl Store {
    /// The journal identifies a message, but evidence and memory can only
    /// identify the session. Reserve the whole session with the task.
    pub fn save_task_evaluation(
        &self,
        split: Split,
        class: Class,
        source: &str,
        change: &str,
        bytes: &[u8],
        session: &str,
    ) -> Result<Entry, StoreError> {
        let tx = self.db.unchecked_transaction()?;
        if !crate::cipher::valid_id(session)
            || tx.execute(
                "UPDATE session SET evaluation_split=?2 WHERE id=?1 AND erased=0
                 AND (evaluation_split IS NULL OR evaluation_split=?2)",
                (session, split.name()),
            )? != 1
        {
            return Err(StoreError::InvalidEvaluation);
        }
        let saved = self.insert_evaluation(&tx, split, class, source, change, bytes)?;
        tx.commit()?;
        Ok(saved)
    }

    /// The caller fingerprints the stable origin and the canonical patch separately.
    /// Repeating the exact import is safe. Neither fingerprint can change splits.
    pub fn save_evaluation(
        &self,
        split: Split,
        class: Class,
        source: &str,
        change: &str,
        bytes: &[u8],
    ) -> Result<Entry, StoreError> {
        let tx = self.db.unchecked_transaction()?;
        let saved = self.insert_evaluation(&tx, split, class, source, change, bytes)?;
        tx.commit()?;
        Ok(saved)
    }

    fn insert_evaluation(
        &self,
        tx: &rusqlite::Transaction<'_>,
        split: Split,
        class: Class,
        source: &str,
        change: &str,
        bytes: &[u8],
    ) -> Result<Entry, StoreError> {
        if !valid_hash(source) || !valid_hash(change) || !(1..=MAX_BYTES).contains(&bytes.len()) {
            return Err(StoreError::InvalidEvaluation);
        }
        let split = split.name();
        let class = match class {
            Class::Positive => "positive",
            Class::Negative => "negative",
            Class::Regression => "regression",
        };
        let existing = tx
            .query_row(
                "SELECT id,source_sha=?1 AND change_sha=?2 AND split=?3 AND class=?4
                 FROM evaluation WHERE source_sha IN (?1,?2) OR change_sha IN (?1,?2)",
                (source, change, split, class),
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, bool>(1)?)),
            )
            .optional()?;
        if let Some((id, identical)) = existing {
            if identical {
                let (saved, data) = self.evaluation(id)?;
                if data == bytes {
                    return Ok(saved);
                }
            }
            return Err(StoreError::InvalidEvaluation);
        }
        if tx
            .prepare("SELECT 1 FROM evaluation_split WHERE digest IN (?1,?2) AND split<>?3")?
            .exists((source, change, split))?
        {
            return Err(StoreError::InvalidEvaluation);
        }
        tx.execute(
            "INSERT INTO evaluation_split(digest,split) VALUES(?1,?3),(?2,?3)
             ON CONFLICT(digest) DO NOTHING",
            (source, change, split),
        )?;
        // Allocate the ID and timestamp before sealing so neither can be reassigned.
        let saved = tx.query_row(
            "INSERT INTO evaluation(source_sha,change_sha,split,class,sealed)
             VALUES(?1,?2,?3,?4,X'') RETURNING id,split,class,created_at",
            (source, change, split, class),
            entry,
        )?;
        let sealed = self.cipher.seal(&saved.context(source, change)?, bytes)?;
        if tx.execute(
            "UPDATE evaluation SET sealed=?1 WHERE id=?2",
            (sealed, saved.id),
        )? != 1
        {
            return Err(StoreError::Corrupt);
        }
        Ok(saved)
    }

    pub fn evaluations(&self) -> Result<Vec<Entry>, StoreError> {
        self.evaluation_entries(None)
    }

    /// List live practice tasks in catalog order without reading their contents.
    pub fn practice_tasks(&self) -> Result<Vec<Entry>, StoreError> {
        self.evaluation_entries(Some(Split::Practice))
    }

    fn evaluation_entries(&self, split: Option<Split>) -> Result<Vec<Entry>, StoreError> {
        Ok(self
            .db
            .prepare(
                "SELECT id,split,class,created_at FROM evaluation
                 WHERE ?1 IS NULL OR split=?1 ORDER BY id",
            )?
            .query_map([split.map(Split::name)], entry)?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Reject a holdout ID before opening the encrypted task.
    pub fn practice_input(&self, id: i64) -> Result<(Entry, Vec<u8>), StoreError> {
        self.read_evaluation(id, Some(Split::Practice))
    }

    pub fn evaluation(&self, id: i64) -> Result<(Entry, Vec<u8>), StoreError> {
        self.read_evaluation(id, None)
    }

    fn read_evaluation(
        &self,
        id: i64,
        split: Option<Split>,
    ) -> Result<(Entry, Vec<u8>), StoreError> {
        let mut query = self.db.prepare(
            "SELECT id,split,class,created_at,source_sha,change_sha,sealed FROM evaluation
             WHERE id=?1 AND (?2 IS NULL OR split=?2)",
        )?;
        let mut rows = query.query((id, split.map(Split::name)))?;
        let row = rows.next()?.ok_or(StoreError::InvalidEvaluation)?;
        let saved = entry(row)?;
        let context = saved.context(&row.get::<_, String>(4)?, &row.get::<_, String>(5)?)?;
        let sealed = row.get_ref(6)?.as_blob().map_err(|_| StoreError::Corrupt)?;
        // The project cipher adds a 24-byte nonce and 16-byte authentication tag.
        if !(41..=MAX_BYTES + 40).contains(&sealed.len()) {
            return Err(StoreError::Corrupt);
        }
        Ok((saved, self.cipher.open(&context, sealed)?))
    }

    /// Remove the encrypted task and its metadata, leaving only digest assignments.
    pub fn remove_evaluation(&self, id: i64) -> Result<(), StoreError> {
        if self
            .db
            .execute("DELETE FROM evaluation WHERE id=?1", [id])?
            != 1
        {
            return Err(StoreError::InvalidEvaluation);
        }
        Ok(())
    }

    /// A holdout is excluded from history replay even after its task is removed.
    pub fn reserved_evaluation(&self, fingerprint: &str) -> Result<bool, StoreError> {
        if !valid_hash(fingerprint) {
            return Err(StoreError::InvalidEvaluation);
        }
        self.holdout_digest(fingerprint)
    }
}
