//! Automatic suspension and non-consuming project advice.
use super::{PackUse, Store, StoreError, Version};
use crate::cipher::random_id;

pub const PACK_LIMIT: usize = 20;
// Trigger window length and number of misfires that suspend the selection.
const CANARY: (usize, usize) = (10, 2);
const ACTIVE: (usize, usize) = (20, 4);
pub const QUIET_TRIGGERS: usize = 20;
pub const INACTIVE_DAYS: i64 = 60;
const INACTIVE_SECONDS: i64 = INACTIVE_DAYS * 24 * 60 * 60;

pub(super) fn history_window() -> usize {
    CANARY.0.max(ACTIVE.0).max(QUIET_TRIGGERS)
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PackNotice {
    pub pack: String,
    pub version: u32,
    pub effect_claim: String,
    pub reason: String,
}

impl Store {
    // The caller holds the transaction and has verified this exact approval.
    // A retiring pin cannot suspend its replacement.
    fn suspend_by_rule(&self, v: &Version, approval: &str, reason: &str) -> Result<(), StoreError> {
        let marker = random_id()?;
        self.db.execute(
            "INSERT INTO approval(id,pack_id,version,content_sha,scope,decision,decided_by)
             VALUES(?1,?2,?3,?4,'project','suspend','rule')",
            (&marker, &v.id, v.version, &v.content_sha),
        )?;
        if self.db.execute(
            "UPDATE approval_report SET withdrawn_at=unixepoch()
             WHERE approval=?1 AND withdrawn_at IS NULL",
            [approval],
        )? != 1
            || self.db.execute(
                "UPDATE pack SET active_version=NULL WHERE id=?1 AND active_version=?2",
                (&v.id, v.version),
            )? != 1
            || self.db.execute(
                "UPDATE pack_version SET state='suspended',verified_on=NULL,effect_claim='unproven'
             WHERE pack_id=?1 AND version=?2 AND state IN ('active','canary')",
                (&v.id, v.version),
            )? != 1
        {
            return Err(StoreError::InvalidPack);
        }
        self.save_decision(v, &marker, "disable", None, Some(reason))?;
        Ok(())
    }

    pub(super) fn check_misfires(
        &self,
        v: &Version,
        approval: &str,
        recent: &[PackUse],
    ) -> Result<(), StoreError> {
        let (window, threshold) = match v.state.as_str() {
            "canary" => CANARY,
            "active" => ACTIVE,
            _ => return Ok(()),
        };
        if recent.iter().take(window).filter(|u| u.misfire()).count() >= threshold {
            self.suspend_by_rule(v, approval, "misfires")?;
        }
        Ok(())
    }

    /// Advice does not change selection. Rule notices persist until a later
    /// user approval, regardless of which surface displayed them first.
    pub fn pack_notices(&self) -> Result<Vec<PackNotice>, StoreError> {
        let now: i64 = self
            .db
            .query_row("SELECT unixepoch()", [], |row| row.get(0))?;
        let mut notices = Vec::new();
        let mut query = self.db.prepare(
            "SELECT a.pack_id,a.version,v.effect_claim FROM approval a
             JOIN pack p ON p.id=a.pack_id JOIN pack_version v
               ON v.pack_id=a.pack_id AND v.version=a.version
             WHERE a.decision='suspend' AND a.decided_by='rule' AND a.scope='project'
             AND p.active_version IS NULL AND v.state='suspended'
             AND NOT EXISTS(SELECT 1 FROM approval newer WHERE newer.pack_id=a.pack_id
                 AND newer.scope='project' AND newer.decision='approve' AND newer.rowid>a.rowid)
             ORDER BY a.rowid",
        )?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let pack: String = row.get(0)?;
            let version = row.get(1)?;
            if let Some(reason) = self
                .read_decisions(&pack)?
                .into_iter()
                .rev()
                .find(|d| {
                    d.version == version
                        && d.action == "disable"
                        && d.actor == "rule"
                        && d.selected.is_none()
                })
                .and_then(|d| d.reason)
            {
                notices.push(PackNotice {
                    pack,
                    version,
                    effect_claim: row.get(2)?,
                    reason,
                });
            }
        }
        for v in self.pack_versions()? {
            if !matches!(v.state.as_str(), "canary" | "active") {
                continue;
            }
            let Some(approval) = self.approved_id(&v)? else {
                continue;
            };
            let recent = self.recent_triggers(&approval)?;
            let since = match recent.last_trigger {
                Some(last) => last,
                None => self.db.query_row(
                    "SELECT created_at FROM approval WHERE id=?1",
                    [&approval],
                    |row| row.get(0),
                )?,
            };
            let reason = if now.saturating_sub(since) >= INACTIVE_SECONDS {
                "inactive"
            } else if recent.uses.len() >= QUIET_TRIGGERS
                && recent
                    .uses
                    .iter()
                    .take(QUIET_TRIGGERS)
                    .all(|u| u.measured.findings == 0)
            {
                "no_findings"
            } else {
                continue;
            };
            notices.push(PackNotice {
                pack: v.id,
                version: v.version,
                effect_claim: v.effect_claim,
                reason: reason.into(),
            });
        }
        Ok(notices)
    }

    pub fn suspend_pack_failure(
        &self,
        id: &str,
        version: u32,
        sha: &str,
        approval: &str,
    ) -> Result<bool, StoreError> {
        let tx = self.db.unchecked_transaction()?;
        let Some(v) = self.pack_version(id, version)? else {
            return Ok(false);
        };
        if !matches!(v.state.as_str(), "canary" | "active")
            || v.content_sha != sha
            || self.approved_id(&v)?.as_deref() != Some(approval)
        {
            return Ok(false);
        }
        self.suspend_by_rule(&v, approval, "pack_failure")?;
        tx.commit()?;
        Ok(true)
    }
}
