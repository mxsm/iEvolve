use super::{DecisionRecord, Store, StoreError, Version};
use rusqlite::OptionalExtension;

impl Store {
    /// All callers hold the transaction that changes the version and pointer.
    /// Retain IDs only. A decision must never duplicate task text or receipts.
    pub(in crate::packs) fn save_decision(
        &self,
        v: &Version,
        marker: &str,
        action: &str,
        selected: Option<&Version>,
        reason: Option<&str>,
    ) -> Result<DecisionRecord, StoreError> {
        let (actor, created_at) = self.db.query_row(
            if action == "confirm" {
                "SELECT confirmed_by,confirmed_at FROM approval_report WHERE approval=?1"
            } else {
                "SELECT decided_by,created_at FROM approval WHERE id=?1"
            },
            [marker],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let approval_id = match action {
            "approve" | "confirm" => Some(marker.to_owned()),
            "reject" => None,
            _ => self
                .db
                .query_row(
                    "SELECT id FROM approval WHERE pack_id=?1 AND version=?2 AND content_sha=?3
                 AND scope='project' AND decision='approve' AND decided_by='user'
                 ORDER BY rowid DESC LIMIT 1",
                    (&v.id, v.version, &v.content_sha),
                    |row| row.get(0),
                )
                .optional()?,
        };
        let (report, report_revision) = self
            .db
            .query_row(
                "SELECT run, revision FROM approval_report WHERE approval=?1",
                [&approval_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .unwrap_or_default();
        let evidence = self.decision_evidence(&v.id, v.version)?;
        let record = DecisionRecord {
            pack: v.id.clone(),
            version: v.version,
            content_sha: v.content_sha.clone(),
            action: action.into(),
            actor,
            created_at,
            approval_id,
            report,
            report_revision,
            review: v.review_id,
            evidence,
            selected: selected.map(|p| p.version),
            effect_claim: v.effect_claim.clone(),
            selected_effect_claim: selected.map(|p| p.effect_claim.clone()),
            reason: reason.map(str::to_owned),
        };
        self.seal_decision(marker, &record)?;
        Ok(record)
    }

    /// Return the authenticated decisions for one pack, oldest first.
    pub fn pack_decisions(&self, id: &str) -> Result<Vec<DecisionRecord>, StoreError> {
        if !self
            .db
            .prepare("SELECT 1 FROM pack WHERE id=?1")?
            .exists([id])?
        {
            return Err(StoreError::InvalidPack);
        }
        self.read_decisions(id)
    }
}
