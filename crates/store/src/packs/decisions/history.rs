use super::{DecisionRecord, Store, StoreError, Version};
use rusqlite::OptionalExtension;

fn context(seq: i64, marker: &str, action: &str, pack: &str) -> Result<Vec<u8>, StoreError> {
    serde_json::to_vec(&("pack-decision/v1", seq, marker, action, pack))
        .map_err(|_| StoreError::Corrupt)
}

impl Store {
    /// Version 16 had only grants and confirmations. Snapshot their surviving
    /// references once, before ordinary startup can expire any source evidence.
    pub(crate) fn import_pack_decisions(&self) -> Result<(), StoreError> {
        if !self
            .db
            .prepare("SELECT 1 FROM pack_decision_import")?
            .exists([])?
        {
            return Ok(());
        }
        let tx = self.db.unchecked_transaction()?;
        {
            let mut query = tx.prepare(
                "SELECT a.id,a.pack_id,a.version,b.proven,b.confirmed_at IS NOT NULL
                 FROM pack_decision_import i JOIN approval a ON a.id=i.decision
                 JOIN approval_report b ON b.approval=a.id ORDER BY a.rowid",
            )?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let marker: String = row.get(0)?;
                let mut v = self
                    .pack_version(&row.get::<_, String>(1)?, row.get(2)?)?
                    .ok_or(StoreError::Corrupt)?;
                v.effect_claim = if row.get(3)? { "positive" } else { "unproven" }.into();
                self.save_decision(&v, &marker, "approve", Some(&v), None)?;
                if row.get(4)? {
                    self.save_decision(&v, &marker, "confirm", Some(&v), None)?;
                }
            }
        }
        tx.execute("DELETE FROM pack_decision_import", [])?;
        tx.commit()?;
        Ok(())
    }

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
        let evidence = self.db.prepare(
            "SELECT evidence_id FROM pack_evidence WHERE pack_id=?1 AND version=?2 ORDER BY evidence_id",
        )?.query_map((&v.id, v.version), |row| row.get(0))?.collect::<rusqlite::Result<_>>()?;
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
        let seq = self.db.query_row(
            "INSERT INTO pack_decision(decision,action,sealed) VALUES(?1,?2,X'') RETURNING seq",
            (marker, action),
            |row| row.get(0),
        )?;
        let bytes = serde_json::to_vec(&record).map_err(|_| StoreError::Corrupt)?;
        let sealed = self
            .cipher
            .seal(&context(seq, marker, action, &v.id)?, &bytes)?;
        if self.db.execute(
            "UPDATE pack_decision SET sealed=?1 WHERE seq=?2",
            (sealed, seq),
        )? != 1
        {
            return Err(StoreError::Corrupt);
        }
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
        let mut query = self.db.prepare(
            "SELECT d.seq,d.decision,d.action,d.sealed,a.version,a.content_sha,a.decided_by,
                    a.scope,a.decision,a.created_at
             FROM pack_decision d JOIN approval a ON a.id=d.decision
             WHERE a.pack_id=?1 ORDER BY d.seq",
        )?;
        let mut rows = query.query([id])?;
        let mut records = Vec::new();
        while let Some(row) = rows.next()? {
            let action: String = row.get(2)?;
            let aad = context(row.get(0)?, &row.get::<_, String>(1)?, &action, id)?;
            let bytes = self.cipher.open(
                &aad,
                row.get_ref(3)?.as_blob().map_err(|_| StoreError::Corrupt)?,
            )?;
            let record: DecisionRecord =
                serde_json::from_slice(&bytes).map_err(|_| StoreError::Corrupt)?;
            let expected = match action.as_str() {
                "confirm" => "approve",
                "disable" => "suspend",
                other => other,
            };
            if record.pack != id
                || record.action != action
                || record.version != row.get::<_, u32>(4)?
                || record.content_sha != row.get::<_, String>(5)?
                || record.actor != row.get::<_, String>(6)?
                || row.get::<_, String>(7)? != "project"
                || row.get::<_, String>(8)? != expected
                || (action != "confirm" && record.created_at != row.get::<_, i64>(9)?)
            {
                return Err(StoreError::Corrupt);
            }
            records.push(record);
        }
        Ok(records)
    }
}
