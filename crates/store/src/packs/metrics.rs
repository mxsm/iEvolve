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

// Keep the public observation number fixed when a skipped task first
// triggers on resume. Both timing fields stay inside the encrypted payload.
#[derive(Serialize, Deserialize)]
struct Observation {
    #[serde(flatten)]
    usage: PackUse,
    #[serde(default)]
    order: i64,
    #[serde(default)]
    last_trigger: i64,
}

pub(super) struct Recent {
    pub uses: Vec<PackUse>,
    pub last_trigger: Option<i64>,
    next_order: i64,
}

const USES: &str = "SELECT u.number,u.created_at,u.approval,u.task_sha,a.pack_id,a.version,
    a.content_sha,u.sealed FROM pack_use u JOIN approval a ON a.id=u.approval";

fn context(approval: &str, task_sha: &str, content_sha: &str) -> Result<Vec<u8>, StoreError> {
    serde_json::to_vec(&("pack-use/v1", approval, task_sha, content_sha))
        .map_err(|_| StoreError::Corrupt)
}

impl Store {
    fn open_use(&self, row: &rusqlite::Row<'_>) -> Result<(Observation, Vec<u8>), StoreError> {
        let aad = context(
            &row.get::<_, String>(2)?,
            &row.get::<_, String>(3)?,
            &row.get::<_, String>(6)?,
        )?;
        let sealed = row.get_ref(7)?.as_blob().map_err(|_| StoreError::Corrupt)?;
        let mut entry: Observation = serde_json::from_slice(&self.cipher.open(&aad, sealed)?)
            .map_err(|_| StoreError::Corrupt)?;
        let saved = &entry.usage;
        if saved.number != row.get::<_, i64>(0)?
            || saved.created_at != row.get::<_, i64>(1)?
            || saved.pack != row.get::<_, String>(4)?
            || saved.version != row.get::<_, u32>(5)?
        {
            return Err(StoreError::Corrupt);
        }
        // Version 18 has only the first observation time and serial.
        if saved.measured.triggered && entry.order == 0 {
            entry.order = saved.number;
            entry.last_trigger = saved.created_at;
        }
        Ok((entry, aad))
    }

    fn use_by_number(&self, id: &str, number: i64) -> Result<(Observation, Vec<u8>), StoreError> {
        let mut query = self
            .db
            .prepare(&format!("{USES} WHERE a.pack_id=?1 AND u.number=?2"))?;
        let mut rows = query.query((id, number))?;
        self.open_use(rows.next()?.ok_or(StoreError::InvalidPack)?)
    }

    pub(super) fn recent_triggers(&self, approval: &str) -> Result<Recent, StoreError> {
        let mut query = self.db.prepare(&format!("{USES} WHERE u.approval=?1"))?;
        let mut rows = query.query([approval])?;
        // Filter and order only after authentication. Skips and resumptions
        // mean a SQL limit on the first observation would omit recent hits.
        let mut triggers = std::collections::BTreeMap::new();
        let mut last_trigger = None;
        while let Some(row) = rows.next()? {
            let (entry, _) = self.open_use(row)?;
            if entry.usage.measured.triggered {
                last_trigger = last_trigger.max(Some(entry.last_trigger));
                triggers.insert(entry.order, entry.usage);
                if triggers.len() > super::monitoring::history_window() {
                    triggers.pop_first();
                }
            }
        }
        Ok(Recent {
            next_order: triggers
                .last_key_value()
                .map_or(1, |(order, _)| order.saturating_add(1)),
            last_trigger,
            uses: triggers.into_values().rev().collect(),
        })
    }

    fn save_use(&self, saved: &Observation, aad: &[u8]) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec(saved).map_err(|_| StoreError::Corrupt)?;
        let sealed = self.cipher.seal(aad, &bytes)?;
        if self.db.execute(
            "UPDATE pack_use SET sealed=?1 WHERE number=?2",
            (sealed, saved.usage.number),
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
            .optional()?
            .map(|number| self.use_by_number(&v.id, number))
            .transpose()?;
        if existing.is_some() && task.starts_with("external-") {
            return Ok(());
        }
        let recent = measured
            .triggered
            .then(|| self.recent_triggers(approval))
            .transpose()?;
        let (mut saved, aad) = if let Some((mut saved, aad)) = existing {
            saved.usage.measured.merge(&segment);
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
            (
                Observation {
                    usage: saved,
                    order: 0,
                    last_trigger: 0,
                },
                context(approval, &task_sha, &v.content_sha)?,
            )
        };
        if let Some(mut recent) = recent {
            if saved.order == 0 {
                saved.order = recent.next_order;
                recent.uses.insert(0, saved.usage.clone());
            } else if let Some(previous) = recent
                .uses
                .iter_mut()
                .find(|u| u.number == saved.usage.number)
            {
                *previous = saved.usage.clone();
            }
            saved.last_trigger = tx.query_row("SELECT unixepoch()", [], |row| row.get(0))?;
            self.check_misfires(v, approval, &recent.uses)?;
        }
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
            .query_and_then([id], |row| self.open_use(row).map(|(saved, _)| saved.usage))?
            .collect()
    }

    pub fn mark_pack_wrong(&self, id: &str, number: i64) -> Result<PackUse, StoreError> {
        if number <= 0 {
            return Err(StoreError::InvalidPack);
        }
        let tx = self.db.unchecked_transaction()?;
        let (mut saved, aad) = self.use_by_number(id, number)?;
        if !saved.usage.measured.triggered {
            return Err(StoreError::InvalidPack);
        }
        if !saved.usage.wrong {
            saved.usage.wrong = true;
            self.save_use(&saved, &aad)?;
            let approval: String = tx.query_row(
                "SELECT approval FROM pack_use WHERE number=?1",
                [number],
                |r| r.get(0),
            )?;
            let v = self
                .pack_version(id, saved.usage.version)?
                .ok_or(StoreError::Corrupt)?;
            if self.approved_id(&v)?.as_deref() == Some(&approval) {
                let recent = self.recent_triggers(&approval)?;
                self.check_misfires(&v, &approval, &recent.uses)?;
            }
        }
        tx.commit()?;
        Ok(saved.usage)
    }
}
