use super::{COLUMNS, Store, StoreError, Version, version};
use rusqlite::OptionalExtension;

impl Store {
    /// Select the project's current versions in stable order, before loading
    /// and validating their bundles with `pack_content`.
    pub fn active_packs(&self) -> Result<Vec<Version>, StoreError> {
        let mut query = self.db.prepare(&format!(
            "SELECT {COLUMNS} FROM pack_version
             WHERE (pack_id,version) IN (
                 SELECT id,active_version FROM pack WHERE active_version IS NOT NULL
             ) AND state IN ('canary','active') ORDER BY pack_id"
        ))?;
        let mut active = Vec::new();
        for row in query.query_map([], version)? {
            let saved = row?;
            if self.pack_approved(&saved)? {
                active.push(saved);
            }
        }
        Ok(active)
    }

    /// Resume only the journaled version. A withdrawal returns None. A
    /// missing or mismatched version means the journal and catalog disagree.
    pub fn pinned_pack(
        &self,
        id: &str,
        number: u32,
        content_sha: &str,
    ) -> Result<Option<Version>, StoreError> {
        let saved = self.pack_version(id, number)?.ok_or(StoreError::Corrupt)?;
        if saved.content_sha != content_sha {
            return Err(StoreError::Corrupt);
        }
        let current: Option<u32> =
            self.db
                .query_row("SELECT active_version FROM pack WHERE id=?1", [id], |row| {
                    row.get(0)
                })?;
        let enabled = match (saved.state.as_str(), current) {
            ("active" | "canary", Some(_)) => true,
            ("retired", Some(replacement)) => replacement != number,
            // Rolling back the very first version leaves no replacement.
            ("retired", None) => self
                .db
                .query_row(
                    "SELECT decision='rollback' AND version=?2 AND content_sha=?3
                     FROM approval WHERE pack_id=?1 AND scope='project'
                     ORDER BY created_at DESC,rowid DESC LIMIT 1",
                    (id, number, content_sha),
                    |row| row.get::<_, bool>(0),
                )
                .optional()?
                .unwrap_or(false),
            _ => false,
        };
        Ok((enabled && self.pack_approved(&saved)?).then_some(saved))
    }

    fn pack_approved(&self, saved: &Version) -> Result<bool, StoreError> {
        // A rollback moves the pointer. It cannot grant or restore approval.
        // Decisions have second precision, so break ties in insertion order.
        let approved = self
            .db
            .prepare_cached(
                "SELECT decision='approve' AND decided_by='user'
                 FROM approval WHERE pack_id=?1 AND version=?2 AND content_sha=?3
                 AND scope='project' AND decision<>'rollback'
                 ORDER BY created_at DESC,rowid DESC LIMIT 1",
            )?
            .query_row((&saved.id, saved.version, &saved.content_sha), |row| {
                row.get::<_, bool>(0)
            })
            .optional()?
            .unwrap_or(false);
        if !approved || saved.source == "user" {
            return Ok(approved);
        }

        // Only a saved review can depend on these optional tables. Deleting
        // one source withdraws the review even if other links survive.
        Ok(self
            .db
            .prepare_cached(
                "SELECT 1 FROM pack_offer o
                 JOIN retrospective_review r ON r.id=o.review
                 JOIN retrospective_source s ON s.job=r.id
                 LEFT JOIN pack_evidence p
                    ON p.evidence_id=s.evidence AND p.pack_id=?1 AND p.version=?2
                 WHERE o.id=?3 AND r.id=?4 AND r.guess=0 AND json_array_length(r.quotes)>0
                 AND NOT EXISTS (SELECT 1 FROM pack_rejection WHERE digest=o.digest)
                 GROUP BY r.id HAVING count(*)=count(p.evidence_id)",
            )?
            .exists((&saved.id, saved.version, saved.offer_id, saved.review_id))?)
    }
}
