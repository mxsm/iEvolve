//! User decisions and their project-local audit trail.
use super::{Store, StoreError, TRIAL_USES, Version};
use crate::{cipher::random_id, proposals::valid_reason};
use rusqlite::OptionalExtension;
use secrecy::SecretString;

mod history;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DecisionRecord {
    pub pack: String,
    pub version: u32,
    pub content_sha: String,
    pub action: String,
    pub actor: String,
    pub created_at: i64,
    pub approval_id: Option<String>,
    pub report: Option<i64>,
    pub report_revision: Option<i64>,
    pub review: Option<i64>,
    pub evidence: Vec<i64>,
    pub selected: Option<u32>,
    pub effect_claim: String,
    pub selected_effect_claim: Option<String>,
    pub reason: Option<String>,
}

impl Store {
    fn selected_version(&self, id: &str) -> Result<Option<Version>, StoreError> {
        let selected: Option<u32> = self
            .db
            .query_row("SELECT active_version FROM pack WHERE id=?1", [id], |row| {
                row.get(0)
            })
            .optional()?
            .ok_or(StoreError::InvalidPack)?;
        selected
            .map(|n| self.pack_version(id, n)?.ok_or(StoreError::Corrupt))
            .transpose()
    }

    fn user_decision(&self, v: &Version, action: &str) -> Result<String, StoreError> {
        let id = random_id()?;
        self.db.execute(
            "INSERT INTO approval(id,pack_id,version,content_sha,scope,decision,decided_by)
             VALUES(?1,?2,?3,?4,'project',?5,'user')",
            (&id, &v.id, v.version, &v.content_sha, action),
        )?;
        Ok(id)
    }

    /// Both rejection entry points use the caller's transaction. A queue
    /// rejection covers the complete offer, including earlier draft wording.
    pub(crate) fn reject_draft(
        &self,
        v: &Version,
        reason: &str,
    ) -> Result<DecisionRecord, StoreError> {
        let selected = self.selected_version(&v.id)?;
        if selected.as_ref().is_some_and(|a| a.version == v.version)
            || self.db.execute(
                "UPDATE pack_version SET state='rejected'
             WHERE pack_id=?1 AND version=?2 AND state IN ('draft','practiced')
             AND NOT EXISTS (SELECT 1 FROM approval WHERE pack_id=?1 AND version=?2
                             AND scope='project' AND decision='approve')",
                (&v.id, v.version),
            )? != 1
        {
            return Err(StoreError::InvalidPack);
        }
        let decision = self.user_decision(v, "reject")?;
        self.save_decision(v, &decision, "reject", selected.as_ref(), Some(reason))
    }

    pub fn reject_pack_version(
        &self,
        id: &str,
        version: u32,
        reason: &str,
        secret: &SecretString,
    ) -> Result<DecisionRecord, StoreError> {
        if !valid_reason(reason, secret) {
            return Err(StoreError::InvalidPack);
        }
        let tx = self.db.unchecked_transaction()?;
        let v = self
            .pack_version(id, version)?
            .ok_or(StoreError::InvalidPack)?;
        let record = match v.offer_id {
            Some(offer) => self
                .reject_offer(offer, reason)?
                .into_iter()
                .find(|r| r.pack == id && r.version == version)
                .ok_or(StoreError::InvalidPack)?,
            None => self.reject_draft(&v, reason)?,
        };
        tx.commit()?;
        Ok(record)
    }

    pub fn disable_pack(&self, id: &str) -> Result<DecisionRecord, StoreError> {
        self.switch_pack(id, false)
    }

    pub fn rollback_pack(&self, id: &str) -> Result<DecisionRecord, StoreError> {
        self.switch_pack(id, true)
    }

    // A rollback follows grants, not version numbers. Starting strictly before
    // the current grant prevents two consecutive rollbacks from toggling versions.
    fn previous_approval(&self, current: &Version) -> Result<Option<Version>, StoreError> {
        let mut query = self.db.prepare(
            "SELECT a.id,a.version,b.confirmed_by IS NOT NULL FROM approval a
             JOIN approval_report b ON b.approval=a.id
             JOIN pack_version v ON v.pack_id=a.pack_id AND v.version=a.version
             WHERE a.pack_id=?1 AND a.scope='project' AND a.decision='approve'
             AND a.decided_by='user' AND b.withdrawn_at IS NULL AND v.state='retired'
             AND (b.confirmed_by IS NULL OR (SELECT count(*) FROM pack_trial WHERE approval=a.id)>=?3)
             AND a.rowid < (SELECT max(rowid) FROM approval WHERE pack_id=?1 AND version=?2
                 AND decision='approve' AND decided_by='user' AND scope='project')
             ORDER BY a.rowid DESC",
        )?;
        let mut rows = query.query((&current.id, current.version, TRIAL_USES))?;
        while let Some(row) = rows.next()? {
            let mut v = self
                .pack_version(&current.id, row.get(1)?)?
                .ok_or(StoreError::Corrupt)?;
            let live = match self.approved_id(&v) {
                Ok(Some(id)) => id,
                Ok(None) | Err(StoreError::Corrupt) => continue,
                Err(StoreError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            if live == row.get::<_, String>(0)? {
                v.state = if row.get(2)? { "active" } else { "canary" }.into();
                return Ok(Some(v));
            }
        }
        Ok(None)
    }

    fn switch_pack(&self, id: &str, rollback: bool) -> Result<DecisionRecord, StoreError> {
        let tx = self.db.unchecked_transaction()?;
        let current = self
            .selected_version(id)?
            .filter(|v| matches!(v.state.as_str(), "active" | "canary"))
            .ok_or(StoreError::InvalidPack)?;
        let (next, action, decision, state) = if rollback {
            (
                self.previous_approval(&current)?,
                "rollback",
                "rollback",
                "retired",
            )
        } else {
            (None, "disable", "suspend", "suspended")
        };
        let marker = self.user_decision(&current, decision)?;
        #[cfg(test)]
        super::interruption::checkpoint(self, "before-switch")?;
        if tx.execute(
            "UPDATE pack_version SET state=?3 WHERE pack_id=?1 AND version=?2 AND state=?4",
            (id, current.version, state, &current.state),
        )? != 1
        {
            return Err(StoreError::InvalidPack);
        }
        if let Some(v) = &next && tx.execute(
            "UPDATE pack_version SET state=?3 WHERE pack_id=?1 AND version=?2 AND state='retired'",
            (id, v.version, &v.state),
        )? != 1 {
            return Err(StoreError::InvalidPack);
        }
        if tx.execute(
            "UPDATE pack SET active_version=?3 WHERE id=?1 AND active_version=?2",
            (id, current.version, next.as_ref().map(|v| v.version)),
        )? != 1
        {
            return Err(StoreError::InvalidPack);
        }
        let record = self.save_decision(&current, &marker, action, next.as_ref(), None)?;
        #[cfg(test)]
        super::interruption::checkpoint(self, "before-commit")?;
        tx.commit()?;
        #[cfg(test)]
        super::interruption::checkpoint(self, "after-commit")?;
        Ok(record)
    }
}
