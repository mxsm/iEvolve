//! Immutable project-local bundles. A draft never grants authority.
use crate::{Store, StoreError};

mod answers;
mod approval;
mod decisions;
mod metrics;
mod monitoring;
mod selection;
pub use approval::{ApprovalTarget, TRIAL_USES};
pub use decisions::DecisionRecord;
pub use metrics::{Measurements, PackUse};
pub use monitoring::{INACTIVE_DAYS, PACK_LIMIT, PackNotice, QUIET_TRIGGERS};

/// Runtime has already validated the four components as a single policy.
#[derive(Clone, Copy)]
pub struct Draft<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub version: u32,
    pub bytes: &'a [u8],
    pub offer_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Version {
    pub id: String,
    pub title: String,
    pub version: u32,
    pub content_sha: String,
    pub parent_version: Option<u32>,
    pub source: String,
    pub offer_id: Option<i64>,
    pub review_id: Option<i64>,
    pub state: String,
    pub effect_claim: String,
    pub created_at: i64,
}

const COLUMNS: &str = "pack_id,title,version,content_sha,parent_version,source,offer_id,
    review_id,state,effect_claim,created_at";

fn version(row: &rusqlite::Row<'_>) -> rusqlite::Result<Version> {
    Ok(Version {
        id: row.get(0)?,
        title: row.get(1)?,
        version: row.get(2)?,
        content_sha: row.get(3)?,
        parent_version: row.get(4)?,
        source: row.get(5)?,
        offer_id: row.get(6)?,
        review_id: row.get(7)?,
        state: row.get(8)?,
        effect_claim: row.get(9)?,
        created_at: row.get(10)?,
    })
}

impl Store {
    pub(crate) fn pack_version(
        &self,
        id: &str,
        number: u32,
    ) -> Result<Option<Version>, StoreError> {
        use rusqlite::OptionalExtension;
        Ok(self
            .db
            .query_row(
                &format!("SELECT {COLUMNS} FROM pack_version WHERE pack_id=?1 AND version=?2"),
                (id, number),
                version,
            )
            .optional()?)
    }

    /// Resolve the origin from a live, supported offer. The caller cannot supply
    /// a review number, evidence list or a practice outcome.
    fn pack_origin(&self, offer: i64, id: &str) -> Result<(i64, bool), StoreError> {
        use rusqlite::OptionalExtension;
        let settings = self.queue_settings()?;
        if !settings.pack_retention || settings.paused || !self.collecting()? {
            return Err(StoreError::InvalidPack);
        }
        self.init_practice()?;
        let (review, verdict) = self
            .db
            .query_row(
                "SELECT o.review,p.verdict FROM pack_offer o
                JOIN retrospective_review r ON r.id=o.review
                LEFT JOIN practice_run p ON p.offer=o.id
             WHERE o.id=?1 AND r.guess=0 AND json_array_length(r.quotes)>0
             AND NOT EXISTS (SELECT 1 FROM pack_rejection WHERE digest=o.digest)
             AND NOT EXISTS (SELECT 1 FROM pack_version WHERE offer_id=o.id AND pack_id<>?2)",
                (offer, id),
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .optional()?
            .ok_or(StoreError::InvalidPack)?;
        let saved: i64 = self.db.query_row(
            "SELECT count(*) FROM pack_version WHERE offer_id=?1",
            [offer],
            |row| row.get(0),
        )?;
        if saved > 0 {
            // Do not replace the version of a queued or in-flight attempt.
            let revisions: i64 = self.db.query_row(
                "SELECT count(*) FROM practice_attempt
                 WHERE offer=?1 AND verdict='evidence_mismatch'",
                [offer],
                |row| row.get(0),
            )?;
            if verdict.as_deref() != Some("evidence_mismatch") || saved > revisions {
                return Err(StoreError::InvalidPack);
            }
        }
        // A project upgraded after successful practice already has a receipt.
        Ok((review, verdict.as_deref() == Some("passed")))
    }

    /// Register the encrypted blob and its lineage together. If publication
    /// fails, normal startup cleanup reclaims the unregistered file.
    pub fn save_pack(&self, draft: Draft<'_>) -> Result<Version, StoreError> {
        use rusqlite::OptionalExtension;
        let Draft {
            id,
            title,
            version: number,
            bytes,
            offer_id,
        } = draft;
        if bytes.is_empty() || number == 0 || title.trim().is_empty() {
            return Err(StoreError::InvalidPack);
        }
        if let Some(saved) = self.pack_version(id, number)? {
            if saved.offer_id != offer_id
                || saved.title != title
                || saved.state == "rejected"
                || self.read_blob(&saved.content_sha)? != bytes
            {
                return Err(StoreError::InvalidPack);
            }
            return Ok(saved);
        }
        let previous = self
            .db
            .query_row(
                "SELECT version,source FROM pack_version
                 WHERE pack_id=?1 ORDER BY version DESC LIMIT 1",
                [id],
                |r| Ok((r.get::<_, u32>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        let source = if offer_id.is_some() { "review" } else { "user" };
        if previous
            .as_ref()
            .is_some_and(|(n, origin)| number <= *n || origin != source)
        {
            return Err(StoreError::InvalidPack);
        }
        let parent = previous.map(|(n, _)| n);
        let (review, state) = match offer_id {
            Some(offer) => {
                let (review, passed) = self.pack_origin(offer, id)?;
                (Some(review), if passed { "practiced" } else { "draft" })
            }
            None => (None, "draft"),
        };
        let tx = self.db.unchecked_transaction()?;
        let sha = self.put_blob(bytes)?;
        tx.execute(
            "INSERT INTO pack(id,title) VALUES(?1,?2)
            ON CONFLICT(id) DO UPDATE SET title=excluded.title",
            (id, title),
        )?;
        tx.execute(
            "INSERT INTO pack_version(pack_id,title,version,content_sha,parent_version,
                source,offer_id,review_id,state)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            (
                id, title, number, sha, parent, source, offer_id, review, state,
            ),
        )?;
        if let Some(review) = review {
            // Losing any assigned source withdraws the entire retrospective.
            let linked = tx.execute(
                "INSERT INTO pack_evidence(pack_id,version,evidence_id)
                 SELECT ?1,?2,evidence FROM retrospective_source WHERE job=?3",
                (id, number, review),
            )?;
            if linked == 0 {
                return Err(StoreError::Corrupt);
            }
        }
        let saved = self.pack_version(id, number)?.ok_or(StoreError::Corrupt)?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn pack_versions(&self) -> Result<Vec<Version>, StoreError> {
        Ok(self
            .db
            .prepare(&format!(
                "SELECT {COLUMNS} FROM pack_version ORDER BY pack_id,version DESC"
            ))?
            .query_map([], version)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn pack_content(&self, id: &str, number: u32) -> Result<Vec<u8>, StoreError> {
        let saved = self.pack_version(id, number)?.ok_or(StoreError::Missing)?;
        self.read_blob(&saved.content_sha)
    }
}

#[cfg(test)]
mod interruption;
#[cfg(test)]
mod tests;
