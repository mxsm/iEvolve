use super::{COLUMNS, PACK_LIMIT, Store, StoreError, Version, version};
use rusqlite::OptionalExtension;

impl Store {
    /// Select only current, authenticated versions in stable order.
    pub fn active_packs(&self) -> Result<Vec<Version>, StoreError> {
        self.live_selections(None)
    }

    /// A newer comparison can invalidate a grant without moving its pointer.
    /// Count the other live selections inside the transaction that fills a slot.
    pub(super) fn require_pack_slot(&self, id: &str) -> Result<(), StoreError> {
        if self.live_selections(Some(id))?.len() >= PACK_LIMIT {
            return Err(StoreError::PackLimit);
        }
        Ok(())
    }

    fn live_selections(&self, exclude: Option<&str>) -> Result<Vec<Version>, StoreError> {
        let mut query = self.db.prepare(&format!(
            "SELECT {COLUMNS} FROM pack_version
             WHERE (pack_id,version) IN (
                 SELECT id,active_version FROM pack WHERE active_version IS NOT NULL
             ) AND state IN ('canary','active') AND (?1 IS NULL OR pack_id<>?1) ORDER BY pack_id"
        ))?;
        let mut active = Vec::new();
        for row in query.query_map([exclude], version)? {
            let saved = row?;
            if self.approved_id(&saved)?.is_some() {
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
        Ok(self
            .pinned_approval(id, number, content_sha)?
            .map(|(v, _)| v))
    }

    /// Authenticate a pin and its original decision with a single report read.
    pub fn pinned_approval(
        &self,
        id: &str,
        number: u32,
        content_sha: &str,
    ) -> Result<Option<(Version, String)>, StoreError> {
        let saved = self.pack_version(id, number)?.ok_or(StoreError::Corrupt)?;
        if saved.content_sha != content_sha {
            return Err(StoreError::Corrupt);
        }
        Ok(self.approved_id(&saved)?.map(|approval| (saved, approval)))
    }

    pub(super) fn pin_enabled(&self, saved: &Version) -> Result<bool, StoreError> {
        let id = &saved.id;
        let number = saved.version;
        let current: Option<u32> =
            self.db
                .query_row("SELECT active_version FROM pack WHERE id=?1", [id], |row| {
                    row.get(0)
                })?;
        Ok(match (saved.state.as_str(), current) {
            ("active" | "canary", Some(selected)) => selected == number,
            ("retired", Some(replacement)) => replacement != number,
            // Multiple rollbacks can leave several pinned tasks with no replacement.
            ("retired", None) => self
                .db
                .query_row(
                    "SELECT decision='rollback' AND version=?2 AND content_sha=?3
                     FROM approval WHERE pack_id=?1 AND version=?2 AND scope='project'
                     ORDER BY created_at DESC,rowid DESC LIMIT 1",
                    (id, number, &saved.content_sha),
                    |row| row.get::<_, bool>(0),
                )
                .optional()?
                .unwrap_or(false),
            _ => false,
        })
    }

    pub(super) fn pack_sources_live(&self, saved: &Version) -> Result<bool, StoreError> {
        if saved.source == "user" {
            return Ok(true);
        }

        // Only a saved review can depend on these optional tables. Deleting
        // one source withdraws the review even if other links survive.
        Ok(self
            .db
            .prepare_cached(
                "SELECT 1 FROM pack_offer o
                 JOIN retrospective_review r ON r.id=o.review
                 JOIN retrospective_source s ON s.job=r.id
                 LEFT JOIN evidence e ON e.id=s.evidence
                 LEFT JOIN pack_evidence p
                    ON p.evidence_id=s.evidence AND p.pack_id=?1 AND p.version=?2
                 WHERE o.id=?3 AND r.id=?4 AND r.guess=0 AND json_array_length(r.quotes)>0
                 AND NOT EXISTS (SELECT 1 FROM pack_withdrawal WHERE pack_id=?1 AND version=?2)
                 AND NOT EXISTS (SELECT 1 FROM pack_rejection WHERE digest=o.digest)
                 GROUP BY r.id HAVING count(*)=count(p.evidence_id) AND count(*)=count(e.id)",
            )?
            .exists((&saved.id, saved.version, saved.offer_id, saved.review_id))?)
    }
}
