//! Project approval of one immutable version and one authenticated comparison.
use super::{Store, StoreError, Version};
use crate::{blob::digest, cipher::random_id, eval::runs::Saved};
use rusqlite::OptionalExtension;

pub const TRIAL_USES: u32 = 3;

/// Snapshot for a user decision. Keep the comparison body out of this value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalTarget {
    pub version: Version,
    pub run: i64,
    pub revision: i64,
    pub uses: u32,
    pub decision: Option<String>,
    pub active: Option<u32>,
    project: String,
    report_sha: String,
    newest: u32,
    last_decision: Option<String>,
}

impl Store {
    /// Verify the actual bundle and the newest encrypted run. A withdrawn
    /// comparison must never fall back to an earlier, successful one.
    fn pack_report(&self, v: &Version) -> Result<Option<Saved>, StoreError> {
        if !self.pack_sources_live(v)? {
            return Ok(None);
        }
        let Some(report) = self.latest_evaluation_run(&v.id, v.version)? else {
            return Ok(None);
        };
        if report.content_sha != v.content_sha {
            return Err(StoreError::Corrupt);
        }
        self.read_blob(&v.content_sha)?;
        Ok(Some(report))
    }

    fn bound_decision(
        &self,
        v: &Version,
        report: &Saved,
        hash: &str,
    ) -> Result<Option<String>, StoreError> {
        // Resolve the last project decision before checking its binding.
        // A later rejection or unbound row must block every earlier approval.
        Ok(self
            .db
            .query_row(
                "SELECT a.id FROM approval a JOIN approval_report b ON b.approval=a.id
                 WHERE a.id=(
                    SELECT id FROM approval WHERE pack_id=?1 AND version=?2
                    AND scope='project' AND decision<>'rollback'
                    ORDER BY created_at DESC,rowid DESC LIMIT 1
                 ) AND a.content_sha=?3 AND a.decision='approve' AND a.decided_by='user'
                 AND b.run=?4 AND b.revision=?5 AND b.report_sha=?6 AND b.withdrawn_at IS NULL
                 AND ?7=CASE WHEN b.proven THEN 'positive' ELSE 'unproven' END
                 AND (?8='retired' OR (?8='canary' AND b.confirmed_at IS NULL)
                     OR (?8='active' AND b.confirmed_by='user' AND
                         (SELECT count(*) FROM pack_trial WHERE approval=a.id)>=?9))",
                (
                    &v.id,
                    v.version,
                    &v.content_sha,
                    report.id,
                    report.revision,
                    hash,
                    &v.effect_claim,
                    &v.state,
                    TRIAL_USES,
                ),
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Identify the user decision behind a live pack pin. Keep the store lock
    /// while comparing this ID and recording a match for that same approval.
    pub fn approved_id(&self, v: &Version) -> Result<Option<String>, StoreError> {
        if self.pack_version(&v.id, v.version)?.as_ref() != Some(v) || !self.pin_enabled(v)? {
            return Ok(None);
        }
        let Some(report) = self.pack_report(v)? else {
            return Ok(None);
        };
        self.bound_decision(v, &report, &digest(&report.body))
    }

    fn approval_snapshot(
        &self,
        id: &str,
        number: u32,
    ) -> Result<(ApprovalTarget, Saved), StoreError> {
        let version = self
            .pack_version(id, number)?
            .ok_or(StoreError::InvalidPack)?;
        let report = self
            .pack_report(&version)?
            .ok_or(StoreError::InvalidEvaluation)?;
        let report_sha = digest(&report.body);
        let decision = self.bound_decision(&version, &report, &report_sha)?;
        let root = self.root.canonicalize()?;
        let target = self.db.query_row(
            "SELECT active_version, (SELECT max(version) FROM pack_version WHERE pack_id=?1),
             (SELECT id FROM approval WHERE pack_id=?1 ORDER BY rowid DESC LIMIT 1),
             (SELECT count(*) FROM pack_trial WHERE approval=?2),
             (SELECT id FROM store_key WHERE singleton=1)
             FROM pack WHERE id=?1",
            (id, &decision),
            |row| {
                Ok(ApprovalTarget {
                    active: row.get(0)?,
                    newest: row.get(1)?,
                    last_decision: row.get(2)?,
                    uses: row.get(3)?,
                    project: digest(
                        &[
                            row.get::<_, String>(4)?.as_bytes(),
                            root.as_os_str().as_encoded_bytes(),
                        ]
                        .concat(),
                    ),
                    run: report.id,
                    revision: report.revision,
                    decision: decision.clone(),
                    report_sha,
                    version,
                })
            },
        )?;
        Ok((target, report))
    }

    pub fn approval_target(&self, id: &str, version: u32) -> Result<ApprovalTarget, StoreError> {
        Ok(self.approval_snapshot(id, version)?.0)
    }

    fn validate_decision(&self, target: &ApprovalTarget, report: &Saved) -> Result<(), StoreError> {
        let v = &target.version;
        let (current, saved) = self.approval_snapshot(&v.id, v.version)?;
        if target != &current || report != &saved {
            return Err(StoreError::InvalidPack);
        }
        Ok(())
    }

    /// The runtime checks the independent behavior verdict and collects
    /// consent for every command before passing the reviewed report here.
    pub fn approve_pack(
        &self,
        target: &ApprovalTarget,
        report: &Saved,
        proven: bool,
    ) -> Result<Version, StoreError> {
        let tx = self.db.unchecked_transaction()?;
        self.validate_decision(target, report)?;
        let v = &target.version;
        let selected = target.active == Some(v.version);
        let eligible = match v.state.as_str() {
            "draft" | "practiced" | "behavior_verified" => !selected,
            // A changed comparison needs a new decision and a fresh trial.
            "canary" | "active" => selected && target.decision.is_none(),
            _ => false,
        };
        if !eligible {
            return Err(StoreError::InvalidPack);
        }
        self.require_pack_slot(&v.id)?;
        let approval = random_id()?;
        tx.execute(
            "INSERT INTO approval(id,pack_id,version,content_sha,scope,decision,decided_by)
             VALUES(?1,?2,?3,?4,'project','approve','user')",
            (&approval, &v.id, v.version, &v.content_sha),
        )?;
        tx.execute(
            "INSERT INTO approval_report(approval,run,revision,report_sha,proven)
             VALUES(?1,?2,?3,?4,?5)",
            (
                &approval,
                report.id,
                report.revision,
                &target.report_sha,
                proven,
            ),
        )?;
        tx.execute(
            "UPDATE pack_version SET state='retired' WHERE pack_id=?1 AND version=?2
             AND version<>?3 AND state IN ('canary','active')",
            (&v.id, target.active, v.version),
        )?;
        if tx.execute(
            "UPDATE pack_version SET state='canary', verified_on=date(?3,'unixepoch'),
             effect_claim=CASE WHEN ?4 THEN 'positive' ELSE 'unproven' END
             WHERE pack_id=?1 AND version=?2",
            (&v.id, v.version, report.created_at, proven),
        )? != 1
            || tx.execute(
                "UPDATE pack SET active_version=?2 WHERE id=?1 AND active_version IS ?3",
                (&v.id, v.version, target.active),
            )? != 1
        {
            return Err(StoreError::InvalidPack);
        }
        let saved = self
            .pack_version(&v.id, v.version)?
            .ok_or(StoreError::Corrupt)?;
        self.save_decision(&saved, &approval, "approve", Some(&saved), None)?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn confirm_pack(
        &self,
        target: &ApprovalTarget,
        report: &Saved,
    ) -> Result<Version, StoreError> {
        let tx = self.db.unchecked_transaction()?;
        self.validate_decision(target, report)?;
        let v = &target.version;
        let approval = target.decision.as_ref().ok_or(StoreError::InvalidPack)?;
        if target.active != Some(v.version) || v.state != "canary" || target.uses < TRIAL_USES {
            return Err(StoreError::InvalidPack);
        }
        if tx.execute(
            "UPDATE approval_report SET confirmed_by='user',confirmed_at=unixepoch()
             WHERE approval=?1 AND confirmed_at IS NULL",
            [approval],
        )? != 1
            || tx.execute(
                "UPDATE pack_version SET state='active'
             WHERE pack_id=?1 AND version=?2 AND state='canary'",
                (&v.id, v.version),
            )? != 1
        {
            return Err(StoreError::InvalidPack);
        }
        let saved = self
            .pack_version(&v.id, v.version)?
            .ok_or(StoreError::Corrupt)?;
        self.save_decision(&saved, approval, "confirm", Some(&saved), None)?;
        tx.commit()?;
        Ok(saved)
    }

    /// Count a real trigger once, even across retries and task resumption.
    /// A task pinned to an older selection cannot advance the new trial.
    pub fn record_pack_trial(
        &self,
        id: &str,
        version: u32,
        sha: &str,
        task: &str,
    ) -> Result<(), StoreError> {
        let tx = self.db.unchecked_transaction()?;
        let Some(v) = self.pack_version(id, version)? else {
            return Ok(());
        };
        if v.state != "canary" || v.content_sha != sha {
            return Ok(());
        }
        let Some(approval) = self.approved_id(&v)? else {
            return Ok(());
        };
        if task.trim().is_empty() {
            return Err(StoreError::InvalidPack);
        }
        let key = digest(&[approval.as_bytes(), b"/", task.as_bytes()].concat());
        tx.execute(
            "INSERT INTO pack_trial(approval,task_sha) VALUES(?1,?2) ON CONFLICT DO NOTHING",
            (approval, key),
        )?;
        tx.commit()?;
        Ok(())
    }
}
