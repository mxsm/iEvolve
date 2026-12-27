//! Offers link reviews to the versions saved after successful history replay.
use crate::{Store, StoreError};
use secrecy::SecretString;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Offered {
    pub id: i64,
    pub review: i64,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rejection {
    pub key: String,
    pub reason: String,
}

pub(crate) fn valid_reason(reason: &str, secret: &SecretString) -> bool {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2066}'..='\u{206f}' | '\u{feff}')
    };
    reason.len() <= 2000
        && !reason.trim().is_empty()
        && reason.chars().count() <= 500
        && !reason.chars().any(hidden)
        && !reason.contains("[REDACTED]")
        && !reason.contains("PRIVATE KEY-----")
        && !reason.contains("BEGIN PGP PRIVATE KEY BLOCK")
        && !reason.contains("PuTTY-User-Key-File-")
        && crate::redact::redact(reason, secret) == reason
}

impl Store {
    pub(crate) fn init_pack_proposals(&self) -> Result<(), StoreError> {
        self.init_reviews()?;
        // The offer keeps its review slot after rejection until the review is
        // deleted. A refusal is independent of the source's retention period.
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS pack_offer(
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                review INTEGER NOT NULL UNIQUE REFERENCES retrospective_review(id) ON DELETE CASCADE,
                digest TEXT NOT NULL UNIQUE CHECK(length(digest)=64 AND instr(digest,char(0))=0
                    AND digest NOT GLOB '*[^0-9a-f]*')
             ) STRICT;
             CREATE TABLE IF NOT EXISTS pack_rejection(
                digest TEXT PRIMARY KEY CHECK(length(digest)=64 AND instr(digest,char(0))=0
                    AND digest NOT GLOB '*[^0-9a-f]*'),
                reason BLOB NOT NULL CHECK(length(reason) BETWEEN 1 AND 4096)
             ) STRICT;",
        )?;
        Ok(())
    }

    /// The caller validates the reconstructed pack and supplies a stable change digest.
    /// A newer review replaces a proposal that failed every practice attempt.
    pub fn offer_pack(&self, review_id: i64, key: &str) -> Result<bool, StoreError> {
        if review_id <= 0 || !crate::blob::valid_hash(key) {
            return Err(StoreError::InvalidQueue);
        }
        self.init_practice()?;
        let tx = self.db.unchecked_transaction()?;
        // An exhausted offer may have been replaced. Its saved versions keep
        // the review alive, but the review must never start a second offer.
        if tx
            .prepare("SELECT 1 FROM pack_version WHERE review_id=?1")?
            .exists([review_id])?
        {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM pack_offer WHERE digest=?2 AND review<?1
                AND EXISTS(SELECT 1 FROM retrospective_review WHERE id=?1 AND guess=0
                    AND json_array_length(quotes)>0)
                AND NOT EXISTS(SELECT 1 FROM pack_rejection WHERE digest=?2)
                AND NOT EXISTS(SELECT 1 FROM pack_offer WHERE review=?1)
                AND NOT EXISTS(SELECT 1 FROM practice_attempt
                    WHERE offer=pack_offer.id AND verdict='passed')
                AND (SELECT count(*) FROM practice_attempt WHERE offer=pack_offer.id)>=?3",
            (review_id, key, crate::practice::ATTEMPTS as i64),
        )?;
        let added = tx.execute(
            "INSERT INTO pack_offer(review,digest)
             SELECT id,?2 FROM retrospective_review WHERE id=?1 AND guess=0
                AND json_array_length(quotes)>0
                AND NOT EXISTS(SELECT 1 FROM pack_rejection WHERE digest=?2)
                AND NOT EXISTS(SELECT 1 FROM pack_offer WHERE review=?1 OR digest=?2)
             ON CONFLICT DO NOTHING",
            (review_id, key),
        )? == 1;
        tx.commit()?;
        Ok(added)
    }

    pub fn pack_proposals(&self) -> Result<Vec<Offered>, StoreError> {
        self.init_pack_proposals()?;
        Ok(self
            .db
            .prepare(
                "SELECT p.id,p.review,p.digest FROM pack_offer p
             JOIN retrospective_review r ON r.id=p.review
             WHERE r.guess=0 AND NOT EXISTS(SELECT 1 FROM pack_rejection WHERE digest=p.digest)
             ORDER BY p.id",
            )?
            .query_map([], |row| {
                Ok(Offered {
                    id: row.get(0)?,
                    review: row.get(1)?,
                    key: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn reject_pack(
        &self,
        id: i64,
        reason: &str,
        secret: &SecretString,
    ) -> Result<(), StoreError> {
        if id <= 0 || !valid_reason(reason, secret) {
            return Err(StoreError::InvalidQueue);
        }
        self.init_pack_proposals()?;
        let tx = self.db.unchecked_transaction()?;
        self.reject_offer(id, reason)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn reject_offer(
        &self,
        id: i64,
        reason: &str,
    ) -> Result<Vec<crate::packs::DecisionRecord>, StoreError> {
        use rusqlite::OptionalExtension;
        let key: String = self
            .db
            .query_row(
                "SELECT digest FROM pack_offer p WHERE id=?1
                 AND NOT EXISTS(SELECT 1 FROM pack_rejection WHERE digest=p.digest)
                 AND NOT EXISTS(SELECT 1 FROM pack_version WHERE offer_id=p.id
                    AND state NOT IN ('draft','practiced'))",
                [id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(StoreError::InvalidQueue)?;
        let sealed = self.cipher.seal(
            format!("pack-rejection/{key}").as_bytes(),
            reason.as_bytes(),
        )?;
        self.db.execute(
            "INSERT INTO pack_rejection(digest,reason) VALUES(?1,?2)",
            (key, sealed),
        )?;
        self.pack_versions()?
            .iter()
            .filter(|v| v.offer_id == Some(id))
            .map(|v| self.reject_draft(v, reason))
            .collect()
    }

    pub fn rejected_packs(&self) -> Result<Vec<Rejection>, StoreError> {
        self.init_pack_proposals()?;
        let mut query = self
            .db
            .prepare("SELECT digest,reason FROM pack_rejection ORDER BY rowid")?;
        let mut rows = query.query([])?;
        let mut result = Vec::new();
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let sealed: Vec<u8> = row.get(1)?;
            let bytes = self
                .cipher
                .open(format!("pack-rejection/{key}").as_bytes(), &sealed)?;
            let reason = String::from_utf8(bytes).map_err(|_| StoreError::Corrupt)?;
            result.push(Rejection { key, reason });
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        blob::digest, consolidation::Quote, evidence::Kind, queue::Control, retrospective::Finding,
        tests::Vault,
    };
    use tempfile::tempdir;

    type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn review(store: &Store, guess: bool) -> Test<(i64, i64)> {
        store.set_collection(true)?;
        store.queue_control(Control::Enable)?;
        let text = "Fix code.rs.";
        let id = store
            .collect(
                &store.create_session()?,
                1,
                Kind::Correction,
                text,
                &"".into(),
            )?
            .ok_or("evidence")?;
        let job = store.schedule_review()?.ok_or("review job")?;
        let finding = (!guess).then(|| Finding {
            cause: "Check failed.".into(),
            quotes: vec![Quote {
                id,
                quote: text.into(),
            }],
        });
        assert!(store.save_review(store.review_page(&job, false)?, finding)?);
        Ok((job.id, id))
    }

    #[test]
    fn only_one_pending_reference_per_verified_review_or_change() -> Test {
        let root = tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        let key = digest(b"check/code.rs");
        assert!(!store.offer_pack(1000, &key)?);
        let (guess, _) = review(&store, true)?;
        assert!(!store.offer_pack(guess, &key)?);
        let (id, evidence) = review(&store, false)?;
        for invalid in ["bad".into(), "F".repeat(64), "a".repeat(65), "z".repeat(64)] {
            assert!(store.offer_pack(id, &invalid).is_err());
        }
        assert!(store.offer_pack(id, &key)?);
        assert!(!store.offer_pack(id, &digest(b"other"))?);
        let (another, _) = review(&store, false)?;
        assert!(!store.offer_pack(another, &key)?);
        let pending = store.pack_proposals()?;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].review, id);
        assert_eq!(pending[0].key, key);
        assert!(store.entries()?.is_empty());
        store
            .db
            .execute("DELETE FROM evidence WHERE id=?1", [evidence])?;
        assert!(store.pack_proposals()?.is_empty());
        assert!(
            store
                .reject_pack(pending[0].id, "Gone", &"".into())
                .is_err()
        );
        assert!(store.rejected_packs()?.is_empty());
        assert!(store.offer_pack(another, &key)?);
        Ok(())
    }

    #[test]
    fn a_rejection_survives_source_removal_and_restart_in_just_this_project() -> Test {
        let root = tempdir()?;
        let other = tempdir()?;
        let vault = Vault::default();
        let key = digest(b"check/code.rs");
        let store = Store::open_in(root.path(), &vault)?;
        let (id, source) = review(&store, false)?;
        assert!(store.offer_pack(id, &key)?);
        let offer = store.pack_proposals()?.pop().ok_or("proposal")?;
        let reason = "Covered by the integration suite.";
        store.reject_pack(offer.id, reason, &"".into())?;
        assert!(
            store
                .reject_pack(offer.id, "Overwrite", &"".into())
                .is_err()
        );
        assert!(store.pack_proposals()?.is_empty());
        assert!(!store.offer_pack(id, &digest(b"new-change"))?);
        store
            .db
            .execute("DELETE FROM evidence WHERE id=?1", [source])?;
        assert!(store.reviews()?.is_empty());
        drop(store);

        let store = Store::open_in(root.path(), &vault)?;
        let (next, _) = review(&store, false)?;
        assert!(!store.offer_pack(next, &key)?);
        assert_eq!(
            store.rejected_packs()?,
            [Rejection {
                key: key.clone(),
                reason: reason.into()
            }]
        );
        let separate = Store::open_in(other.path(), &vault)?;
        let (id, _) = review(&separate, false)?;
        assert!(separate.rejected_packs()?.is_empty());
        assert!(separate.offer_pack(id, &key)?);
        Ok(())
    }

    #[test]
    fn an_unsafe_reason_never_consumes_the_offer() -> Test {
        let root = tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        let (id, _) = review(&store, false)?;
        assert!(store.offer_pack(id, &digest(b"check/code.rs"))?);
        let offer = store.pack_proposals()?.pop().ok_or("proposal")?;
        let secret = SecretString::from("synthetic-test-secret");
        for reason in [
            "",
            "  ",
            "bad\nline",
            "label\u{202e}hidden",
            "synthetic-test-secret",
            r"synthetic-test-\u0073ecret",
            "[REDACTED]",
            "-----BEGIN PRIVATE KEY-----",
            &format!("ghp_{}", "a".repeat(32)),
            &"例".repeat(501),
        ] {
            assert!(store.reject_pack(offer.id, reason, &secret).is_err());
        }
        assert!(store.rejected_packs()?.is_empty());
        assert_eq!(store.pack_proposals()?, [offer]);
        Ok(())
    }
}
