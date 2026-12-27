//! One encrypted observation per task and project approval.
use super::{Store, StoreError, Version};
use crate::blob::digest;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Measurements {
    pub triggered: bool,
    pub skips: u64,
    pub findings: u64,
    pub extra_ms: u64,
    pub extra_tokens: u64,
    pub estimated_tokens: u64,
    /// None when there were no matched paths or insufficient evidence.
    pub unchanged: Option<bool>,
}

impl Measurements {
    fn merge(&mut self, next: &Self) {
        self.triggered |= next.triggered;
        self.skips = self.skips.saturating_add(next.skips);
        self.findings = self.findings.saturating_add(next.findings);
        self.extra_ms = self.extra_ms.saturating_add(next.extra_ms);
        self.extra_tokens = self.extra_tokens.saturating_add(next.extra_tokens);
        self.estimated_tokens = self.estimated_tokens.saturating_add(next.estimated_tokens);
        // Any known changed path rules out an unchanged task. A segment
        // without path evidence cannot override an earlier observation.
        self.unchanged = match (self.unchanged, next.unchanged) {
            (Some(a), Some(b)) => Some(a && b),
            (a, b) => a.or(b),
        };
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PackUse {
    pub number: i64,
    pub pack: String,
    pub version: u32,
    pub effect_claim: String,
    pub measured: Measurements,
    pub wrong: bool,
    pub created_at: i64,
}

impl PackUse {
    pub fn misfire(&self) -> bool {
        self.wrong || self.measured.unchanged == Some(true)
    }
}

const USES: &str = "SELECT u.number,u.created_at,u.approval,u.task_sha,a.pack_id,a.version,
    a.content_sha,u.sealed FROM pack_use u JOIN approval a ON a.id=u.approval";

fn context(approval: &str, task_sha: &str, content_sha: &str) -> Result<Vec<u8>, StoreError> {
    serde_json::to_vec(&("pack-use/v1", approval, task_sha, content_sha))
        .map_err(|_| StoreError::Corrupt)
}

impl Store {
    fn open_use(&self, row: &rusqlite::Row<'_>) -> Result<(PackUse, Vec<u8>), StoreError> {
        let aad = context(
            &row.get::<_, String>(2)?,
            &row.get::<_, String>(3)?,
            &row.get::<_, String>(6)?,
        )?;
        let sealed = row.get_ref(7)?.as_blob().map_err(|_| StoreError::Corrupt)?;
        let saved: PackUse = serde_json::from_slice(&self.cipher.open(&aad, sealed)?)
            .map_err(|_| StoreError::Corrupt)?;
        if saved.number != row.get::<_, i64>(0)?
            || saved.created_at != row.get::<_, i64>(1)?
            || saved.pack != row.get::<_, String>(4)?
            || saved.version != row.get::<_, u32>(5)?
        {
            return Err(StoreError::Corrupt);
        }
        Ok((saved, aad))
    }

    fn use_by_number(&self, id: &str, number: i64) -> Result<(PackUse, Vec<u8>), StoreError> {
        let mut query = self
            .db
            .prepare(&format!("{USES} WHERE a.pack_id=?1 AND u.number=?2"))?;
        let mut rows = query.query((id, number))?;
        self.open_use(rows.next()?.ok_or(StoreError::InvalidPack)?)
    }

    fn save_use(&self, saved: &PackUse, aad: &[u8]) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec(saved).map_err(|_| StoreError::Corrupt)?;
        let sealed = self.cipher.seal(aad, &bytes)?;
        if self.db.execute(
            "UPDATE pack_use SET sealed=?1 WHERE number=?2",
            (sealed, saved.number),
        )? != 1
        {
            return Err(StoreError::Corrupt);
        }
        Ok(())
    }

    /// Native tasks submit measurements per segment. Replaying a collected
    /// external receipt must never count the same work twice.
    pub fn record_pack_use(
        &self,
        v: &Version,
        approval: &str,
        task: &str,
        measured: &Measurements,
    ) -> Result<(), StoreError> {
        if !measured.triggered && measured.skips == 0 {
            return Ok(());
        }
        let mut segment = measured.clone();
        if !segment.triggered {
            segment.unchanged = None;
        }
        let tx = self.db.unchecked_transaction()?;
        if task.trim().is_empty() || self.approved_id(v)?.as_deref() != Some(approval) {
            return Err(StoreError::InvalidPack);
        }
        let task_sha = digest(
            &[
                b"pack-use/v1/".as_slice(),
                approval.as_bytes(),
                b"/",
                task.as_bytes(),
            ]
            .concat(),
        );
        let existing = tx
            .query_row(
                "SELECT number FROM pack_use WHERE approval=?1 AND task_sha=?2",
                (approval, &task_sha),
                |row| row.get(0),
            )
            .optional()?;
        let (saved, aad) = if let Some(number) = existing {
            let (mut saved, aad) = self.use_by_number(&v.id, number)?;
            if task.starts_with("external-") {
                return Ok(());
            }
            saved.measured.merge(&segment);
            (saved, aad)
        } else {
            let (number, created_at) = tx.query_row(
                "INSERT INTO pack_use(approval,task_sha,sealed) VALUES(?1,?2,X'')
                 RETURNING number,created_at",
                (approval, &task_sha),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let saved = PackUse {
                number,
                pack: v.id.clone(),
                version: v.version,
                effect_claim: v.effect_claim.clone(),
                measured: segment,
                wrong: false,
                created_at,
            };
            (saved, context(approval, &task_sha, &v.content_sha)?)
        };
        self.save_use(&saved, &aad)?;
        tx.commit()?;
        Ok(())
    }

    /// Read the history across approvals, newest task first.
    pub fn pack_uses(&self, id: &str) -> Result<Vec<PackUse>, StoreError> {
        if !self
            .db
            .prepare("SELECT 1 FROM pack WHERE id=?1")?
            .exists([id])?
        {
            return Err(StoreError::InvalidPack);
        }
        let mut query = self
            .db
            .prepare(&format!("{USES} WHERE a.pack_id=?1 ORDER BY u.number DESC"))?;
        query
            .query_and_then([id], |row| self.open_use(row).map(|(saved, _)| saved))?
            .collect()
    }

    pub fn mark_pack_wrong(&self, id: &str, number: i64) -> Result<PackUse, StoreError> {
        if number <= 0 {
            return Err(StoreError::InvalidPack);
        }
        let tx = self.db.unchecked_transaction()?;
        let (mut saved, aad) = self.use_by_number(id, number)?;
        if !saved.measured.triggered {
            return Err(StoreError::InvalidPack);
        }
        if !saved.wrong {
            saved.wrong = true;
            self.save_use(&saved, &aad)?;
        }
        tx.commit()?;
        Ok(saved)
    }
}
