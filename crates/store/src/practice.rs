//! A practice job records only its verdict. The proposal remains inactive.
use crate::{
    Store, StoreError,
    queue::{Job, Kind},
};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Passed,
    EvidenceMismatch,
    Unavailable,
    Interrupted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticket {
    root: std::path::PathBuf,
    job: Job,
    offer: i64,
}

impl Ticket {
    pub fn offer(&self) -> i64 {
        self.offer
    }
}

impl Store {
    fn init_practice(&self) -> Result<(), StoreError> {
        self.init_pack_proposals()?;
        // Source deletion cascades through the offer. Rejection keeps the
        // offer's review slot, so withdraw its practice row explicitly.
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS practice_run(
                offer INTEGER PRIMARY KEY REFERENCES pack_offer(id) ON DELETE CASCADE,
                job INTEGER NOT NULL UNIQUE REFERENCES queue_job(id),
                attempted INTEGER NOT NULL DEFAULT 0 CHECK(attempted IN (0,1)),
                verdict TEXT CHECK(verdict IN ('passed','evidence_mismatch','unavailable','interrupted'))
             ) STRICT;
             CREATE TRIGGER IF NOT EXISTS reject_practice AFTER INSERT ON pack_rejection BEGIN
                DELETE FROM practice_run WHERE offer=(SELECT id FROM pack_offer WHERE digest=NEW.digest);
             END;
             CREATE TRIGGER IF NOT EXISTS retire_practice AFTER DELETE ON practice_run BEGIN
                UPDATE queue_job SET retired=1 WHERE id=OLD.job AND kind='practice';
             END;",
        )?;
        Ok(())
    }

    fn practice_ready(&self, id: i64) -> Result<bool, StoreError> {
        Ok(self.collecting()?
            && self
                .db
                .prepare(
                    "SELECT 1 FROM pack_offer p JOIN retrospective_review r ON r.id=p.review
             WHERE p.id=?1 AND r.guess=0 AND json_array_length(r.quotes)>0
                AND NOT EXISTS(SELECT 1 FROM pack_rejection WHERE digest=p.digest)
                AND EXISTS(SELECT 1 FROM queue_settings WHERE enabled=1 AND paused=0)",
                )?
                .exists([id])?)
    }

    pub fn practice_verdict(&self, id: i64) -> Result<Option<Verdict>, StoreError> {
        if id <= 0 {
            return Err(StoreError::InvalidQueue);
        }
        self.init_practice()?;
        let verdict: Option<String> = self
            .db
            .query_row(
                "SELECT verdict FROM practice_run WHERE offer=?1 AND verdict IS NOT NULL",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        verdict
            .map(|name| serde_json::from_value(name.into()))
            .transpose()
            .map_err(|_| StoreError::Corrupt)
    }

    pub fn schedule_practice(&self, id: i64) -> Result<Option<Job>, StoreError> {
        if id <= 0 {
            return Err(StoreError::InvalidQueue);
        }
        self.init_practice()?;
        let tx = self.db.unchecked_transaction()?;
        if !self.practice_ready(id)? {
            return Ok(None);
        }
        let run = format!("practice-{id}");
        if self.enqueue(&run, Kind::Practice, -1)? {
            tx.execute(
                "INSERT INTO practice_run(offer,job) VALUES(?1,?2)",
                [id, tx.last_insert_rowid()],
            )?;
        }
        let job = tx
            .query_row(
                "SELECT q.id,q.cursor FROM practice_run p JOIN queue_job q ON q.id=p.job
             WHERE p.offer=?1 AND p.verdict IS NULL AND q.run=?2 AND q.kind='practice'
                AND q.retired=0 AND q.priority=-1",
                (id, &run),
                |row| {
                    Ok(Job {
                        id: row.get(0)?,
                        cursor: row.get(1)?,
                        kind: Kind::Practice,
                        run: run.clone(),
                        priority: -1,
                    })
                },
            )
            .optional()?;
        tx.commit()?;
        Ok(job)
    }

    /// Bind a queue entry to the exact project and proposal before any model access.
    pub fn practice_ticket(&self, job: &Job) -> Result<Option<Ticket>, StoreError> {
        self.init_practice()?;
        if job.kind != Kind::Practice
            || job.priority != -1
            || job.cursor != 0
            || self.next_job()?.as_ref() != Some(job)
        {
            return Ok(None);
        }
        let offer = self
            .db
            .query_row(
                "SELECT offer FROM practice_run WHERE job=?1 AND verdict IS NULL AND attempted=0",
                [job.id],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        let Some(id) = offer else { return Ok(None) };
        if job.run != format!("practice-{id}") || !self.practice_ready(id)? {
            return Ok(None);
        }
        Ok(Some(Ticket {
            root: self.root.clone(),
            job: job.clone(),
            offer: id,
        }))
    }

    /// Called once at the final authorization boundary. Even a dropped future
    /// must leave evidence that the provider may have received the request.
    pub fn begin_practice(&self, ticket: &Ticket) -> Result<bool, StoreError> {
        if self.practice_ticket(&ticket.job)?.as_ref() != Some(ticket) {
            return Ok(false);
        }
        Ok(self.db.execute("UPDATE practice_run SET attempted=1 WHERE offer=? AND job=? AND verdict IS NULL AND attempted=0",
            (ticket.offer,ticket.job.id))?==1)
    }

    /// Only a new exclusive worker can know that no outstanding request
    /// can still checkpoint. Keep the reservation for an interrupted request.
    pub fn recover_practice(&self, _worker: &crate::background::Worker) -> Result<(), StoreError> {
        self.init_practice()?;
        let tx = self.db.unchecked_transaction()?;
        tx.execute("UPDATE practice_run SET verdict='interrupted'
            WHERE attempted=1 AND verdict IS NULL AND job IN (SELECT id FROM queue_job WHERE retired=0 AND kind='practice')",[])?;
        tx.execute(
            "UPDATE queue_job SET retired=1 WHERE retired=0 AND kind='practice'
            AND id IN (SELECT job FROM practice_run WHERE verdict='interrupted')",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn finish_practice(&self, ticket: &Ticket, verdict: Verdict) -> Result<bool, StoreError> {
        if self.root != ticket.root {
            return Ok(false);
        }
        self.save_practice(&ticket.job, ticket.offer, verdict)
    }

    fn save_practice(&self, job: &Job, id: i64, verdict: Verdict) -> Result<bool, StoreError> {
        if id <= 0
            || job.kind != Kind::Practice
            || job.priority != -1
            || job.run != format!("practice-{id}")
        {
            return Ok(false);
        }
        self.init_practice()?;
        let tx = self.db.unchecked_transaction()?;
        if !self.collecting()? || !self.advance_job(job, true)? {
            return Ok(false);
        }
        let value = serde_json::to_value(verdict).map_err(|_| StoreError::Corrupt)?;
        if tx.execute(
            "UPDATE practice_run SET verdict=?3 WHERE offer=?1 AND job=?2 AND verdict IS NULL AND (attempted=1 OR ?3='unavailable')",
            (id, job.id, value.as_str().ok_or(StoreError::Corrupt)?),
        )? != 1
        {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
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

    fn offer(store: &Store) -> Test<(i64, i64)> {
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
        let job = store.schedule_review()?.ok_or("review")?;
        let finding = Finding {
            cause: "Check failed.".into(),
            quotes: vec![Quote {
                id,
                quote: text.into(),
            }],
        };
        assert!(store.save_review(store.review_page(&job, false)?, Some(finding))?);
        assert!(store.offer_pack(job.id, &digest(b"check/code.rs"))?);
        Ok((store.pack_proposals()?.pop().ok_or("offer")?.id, id))
    }

    #[test]
    fn practice_needs_consent_and_resumes_one_low_priority_job() -> Test {
        let root = tempdir()?;
        let vault = Vault::default();
        let store = Store::open_in(root.path(), &vault)?;
        let (id, _) = offer(&store)?;
        assert!(store.schedule_practice(0).is_err());
        assert!(store.schedule_practice(id + 1)?.is_none());
        store.set_collection(false)?;
        assert!(store.schedule_practice(id)?.is_none());
        store.set_collection(true)?;
        store.queue_control(Control::Disable)?;
        assert!(store.schedule_practice(id)?.is_none());
        store.queue_control(Control::Enable)?;
        store.queue_control(Control::Pause)?;
        assert!(store.schedule_practice(id)?.is_none());
        assert!(store.pending()?.is_empty());
        store.queue_control(Control::Resume)?;
        let job = store.schedule_practice(id)?.ok_or("practice")?;
        assert_eq!(job.kind, crate::queue::Kind::Practice);
        assert_eq!(job.run, format!("practice-{id}"));
        assert!(job.priority < 0);
        drop(store);

        let store = Store::open_in(root.path(), &vault)?;
        assert_eq!(store.schedule_practice(id)?.as_ref(), Some(&job));
        assert_eq!(store.pending()?.as_slice(), std::slice::from_ref(&job));
        let mut stale = job.clone();
        stale.cursor += 1;
        assert!(!store.save_practice(&stale, id, Verdict::Passed)?);
        assert!(!store.save_practice(&job, id + 1, Verdict::Passed)?);
        assert_eq!(store.next_job()?.as_ref(), Some(&job));
        store.queue_control(Control::Clear)?;
        assert!(!store.save_practice(&job, id, Verdict::Passed)?);
        assert!(store.schedule_practice(id)?.is_none());
        assert!(store.practice_verdict(id)?.is_none());
        Ok(())
    }

    #[test]
    fn pause_allows_the_inflight_checkpoint_to_finish() -> Test {
        let root = tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        let (id, _) = offer(&store)?;
        let job = store.schedule_practice(id)?.ok_or("practice")?;
        let ticket = store.practice_ticket(&job)?.ok_or("ticket")?;
        assert!(store.begin_practice(&ticket)?);
        store.queue_control(Control::Pause)?;
        assert!(store.save_practice(&job, id, Verdict::Interrupted)?);
        store.queue_control(Control::Resume)?;
        assert!(store.schedule_practice(id)?.is_none());
        Ok(())
    }

    #[test]
    fn withdrawing_an_offer_retires_its_job_and_forgets_any_verdict() -> Test {
        for reject in [true, false] {
            for done in [true, false] {
                let root = tempdir()?;
                let store = Store::open_in(root.path(), &Vault::default())?;
                let (id, source) = offer(&store)?;
                let job = store.schedule_practice(id)?.ok_or("practice")?;
                let ticket = store.practice_ticket(&job)?.ok_or("ticket")?;
                assert!(store.begin_practice(&ticket)?);
                if done {
                    assert!(store.save_practice(&job, id, Verdict::Passed)?);
                    assert_eq!(store.practice_verdict(id)?, Some(Verdict::Passed));
                }
                if reject {
                    store.reject_pack(id, "Already covered", &"".into())?;
                } else {
                    store
                        .db
                        .execute("DELETE FROM evidence WHERE id=?1", [source])?;
                }
                assert!(store.pending()?.is_empty());
                assert!(!store.save_practice(&job, id, Verdict::Interrupted)?);
                assert!(store.schedule_practice(id)?.is_none());
                assert!(store.practice_verdict(id)?.is_none());
            }
        }
        Ok(())
    }

    #[test]
    fn a_verdict_survives_restart_only_in_its_project_and_never_activates_the_offer() -> Test {
        let root = tempdir()?;
        let other = tempdir()?;
        let vault = Vault::default();
        let store = Store::open_in(root.path(), &vault)?;
        let (id, _) = offer(&store)?;
        let job = store.schedule_practice(id)?.ok_or("practice")?;
        let ticket = store.practice_ticket(&job)?.ok_or("ticket")?;
        assert!(store.begin_practice(&ticket)?);
        assert!(!store.begin_practice(&ticket)?);
        assert!(store.finish_practice(&ticket, Verdict::EvidenceMismatch)?);
        drop(store);

        let store = Store::open_in(root.path(), &vault)?;
        assert_eq!(store.practice_verdict(id)?, Some(Verdict::EvidenceMismatch));
        assert!(!store.save_practice(&job, id, Verdict::Passed)?);
        assert!(store.schedule_practice(id)?.is_none());
        assert_eq!(store.pack_proposals()?.len(), 1);
        let second = Store::open_in(other.path(), &vault)?;
        let (same_id, _) = offer(&second)?;
        assert_eq!(same_id, id);
        assert!(second.practice_verdict(id)?.is_none());
        let next = second.schedule_practice(id)?.ok_or("practice")?;
        assert!(!second.begin_practice(&ticket)?);
        assert!(!second.finish_practice(&ticket, Verdict::Passed)?);
        assert!(second.save_practice(&next, id, Verdict::Unavailable)?);
        assert_eq!(second.practice_verdict(id)?, Some(Verdict::Unavailable));
        assert_eq!(store.practice_verdict(id)?, Some(Verdict::EvidenceMismatch));
        Ok(())
    }
}
