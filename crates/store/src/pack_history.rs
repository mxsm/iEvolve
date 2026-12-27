//! A source can be withdrawn by a build without learning. Both builds need
//! the same authenticated grant and suspension records.
use crate::{Store, StoreError};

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

fn context(seq: i64, marker: &str, action: &str, pack: &str) -> Result<Vec<u8>, StoreError> {
    serde_json::to_vec(&("pack-decision/v1", seq, marker, action, pack))
        .map_err(|_| StoreError::Corrupt)
}

impl Store {
    pub(crate) fn seal_decision(
        &self,
        marker: &str,
        record: &DecisionRecord,
    ) -> Result<(), StoreError> {
        let action = &record.action;
        let seq = self.db.query_row(
            "INSERT INTO pack_decision(decision,action,sealed) VALUES(?1,?2,X'') RETURNING seq",
            (marker, action),
            |row| row.get(0),
        )?;
        let bytes = serde_json::to_vec(record).map_err(|_| StoreError::Corrupt)?;
        let sealed = self
            .cipher
            .seal(&context(seq, marker, action, &record.pack)?, &bytes)?;
        if self.db.execute(
            "UPDATE pack_decision SET sealed=?1 WHERE seq=?2",
            (sealed, seq),
        )? != 1
        {
            return Err(StoreError::Corrupt);
        }
        Ok(())
    }

    pub(crate) fn read_decisions(&self, id: &str) -> Result<Vec<DecisionRecord>, StoreError> {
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

    /// Import version 16 approvals even without learning, before deleting
    /// any of their evidence. A later withdrawal needs the original IDs.
    pub(crate) fn import_pack_decisions(&self) -> Result<(), StoreError> {
        let tx = self.db.unchecked_transaction()?;
        if tx
            .prepare("SELECT 1 FROM pack_decision_import")?
            .exists([])?
        {
            let mut query = tx.prepare(
                "SELECT a.id,a.pack_id,a.version,a.content_sha,a.created_at,b.proven,
                        b.confirmed_at,b.run,b.revision,v.review_id
                 FROM pack_decision_import i JOIN approval a ON a.id=i.decision
                 JOIN approval_report b ON b.approval=a.id
                 JOIN pack_version v ON v.pack_id=a.pack_id AND v.version=a.version
                 ORDER BY a.rowid",
            )?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let marker: String = row.get(0)?;
                let pack: String = row.get(1)?;
                let version = row.get(2)?;
                let effect_claim: String = if row.get(5)? { "positive" } else { "unproven" }.into();
                let evidence = self.decision_evidence(&pack, version)?;
                let mut grant = DecisionRecord {
                    pack,
                    version,
                    content_sha: row.get(3)?,
                    action: "approve".into(),
                    actor: "user".into(),
                    created_at: row.get(4)?,
                    approval_id: Some(marker.clone()),
                    report: row.get(7)?,
                    report_revision: row.get(8)?,
                    review: row.get(9)?,
                    evidence,
                    selected: Some(version),
                    selected_effect_claim: Some(effect_claim.clone()),
                    effect_claim,
                    reason: None,
                };
                self.seal_decision(&marker, &grant)?;
                if let Some(confirmed) = row.get(6)? {
                    grant.action = "confirm".into();
                    grant.created_at = confirmed;
                    self.seal_decision(&marker, &grant)?;
                }
            }
            tx.execute("DELETE FROM pack_decision_import", [])?;
        }
        self.seal_withdrawals()?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn decision_evidence(
        &self,
        pack: &str,
        version: u32,
    ) -> Result<Vec<i64>, StoreError> {
        Ok(self.db.prepare(
            "SELECT evidence_id FROM pack_evidence WHERE pack_id=?1 AND version=?2 ORDER BY evidence_id",
        )?.query_map((pack, version), |row| row.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Always called in the deletion or migration transaction. The grant
    /// snapshot still has every reference after the SQL cascade.
    pub(crate) fn seal_withdrawals(&self) -> Result<(), StoreError> {
        let mut query = self.db.prepare(
            "SELECT w.pack_id,w.version,w.marker,a.created_at,w.selected,w.selected_claim
             FROM pack_withdrawal w JOIN approval a ON a.id=w.marker
             WHERE NOT EXISTS(SELECT 1 FROM pack_decision d WHERE d.decision=w.marker)
             ORDER BY a.rowid",
        )?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let pack: String = row.get(0)?;
            let version: u32 = row.get(1)?;
            let Some(mut record) = self
                .read_decisions(&pack)?
                .into_iter()
                .rev()
                .find(|d| d.version == version && d.action == "approve")
            else {
                // Unbound legacy selections have no authenticated grant.
                continue;
            };
            record.action = "disable".into();
            record.actor = "rule".into();
            record.reason = Some("evidence_removed".into());
            record.created_at = row.get(3)?;
            record.selected = row.get(4)?;
            record.selected_effect_claim = row.get(5)?;
            self.seal_decision(&row.get::<_, String>(2)?, &record)?;
        }
        Ok(())
    }
}
