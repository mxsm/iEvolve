//! A practice job records only its verdict. The proposal remains inactive.
//! A failed proposal gets a new job, up to `ATTEMPTS` in total.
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

pub const ATTEMPTS: usize = 3;

// Keep the first name as it was, so jobs of older versions stay valid.
fn run_name(offer: i64, number: usize) -> String {
    if number == 1 {
        format!("practice-{offer}")
    } else {
        format!("practice-{offer}-{number}")
    }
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
    pub(crate) fn init_practice(&self) -> Result<(), StoreError> {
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
             END;
             CREATE TABLE IF NOT EXISTS practice_attempt(
                offer INTEGER NOT NULL REFERENCES pack_offer(id) ON DELETE CASCADE,
                number INTEGER NOT NULL,
                verdict TEXT NOT NULL,
                at INTEGER NOT NULL DEFAULT(unixepoch()),
                PRIMARY KEY(offer,number)
             ) STRICT;
             CREATE TRIGGER IF NOT EXISTS keep_attempt AFTER UPDATE OF verdict ON practice_run
                WHEN NEW.verdict IS NOT NULL BEGIN
                INSERT INTO practice_attempt(offer,number,verdict)
                SELECT NEW.offer,count(*)+1,NEW.verdict FROM practice_attempt WHERE offer=NEW.offer;
             END;
             CREATE TRIGGER IF NOT EXISTS forget_attempts AFTER DELETE ON practice_run BEGIN
                DELETE FROM practice_attempt WHERE offer=OLD.offer;
             END;
             INSERT INTO practice_attempt(offer,number,verdict,at)
                SELECT offer,1,verdict,0 FROM practice_run r WHERE verdict IS NOT NULL
                AND NOT EXISTS(SELECT 1 FROM practice_attempt WHERE offer=r.offer);",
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
                        AND EXISTS(SELECT 1 FROM queue_settings
                            WHERE enabled=1 AND paused=0 AND pack_retention=1)",
                )?
                .exists([id])?)
    }

    /// The latest result.
    pub fn practice_verdict(&self, id: i64) -> Result<Option<Verdict>, StoreError> {
        Ok(self.practice_attempts(id)?.pop())
    }

    /// Every result of this proposal, oldest first.
    pub fn practice_attempts(&self, id: i64) -> Result<Vec<Verdict>, StoreError> {
        if id <= 0 {
            return Err(StoreError::InvalidQueue);
        }
        self.init_practice()?;
        self.db
            .prepare("SELECT verdict FROM practice_attempt WHERE offer=?1 ORDER BY number")?
            .query_map([id], |row| row.get::<_, String>(0))?
            .map(|name| serde_json::from_value(name?.into()).map_err(|_| StoreError::Corrupt))
            .collect()
    }

    /// Clearing the queue also gives up on proposals that wait for another
    /// attempt. Taking the name of the next job keeps it from being created.
    pub(crate) fn clear_practice(&self) -> Result<(), StoreError> {
        self.init_practice()?;
        self.db.execute(
            "UPDATE queue_job SET run='cleared-'||id WHERE kind='practice'
             AND retired=1 AND run='deferred-'||id",
            [],
        )?;
        self.db.execute(
            "INSERT INTO queue_job(run,kind,priority,retired)
             SELECT 'practice-'||offer||'-'||(1+(SELECT count(*) FROM practice_attempt a
                WHERE a.offer=r.offer)),'practice',-1,1
             FROM practice_run r WHERE verdict IS NOT NULL AND verdict<>'passed'
             ON CONFLICT DO NOTHING",
            [],
        )?;
        Ok(())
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
        let number = self.practice_attempts(id)?.len() + 1;
        let run = run_name(id, number);
        // A wrong answer can be tried again at once with a revised wording.
        // Other failures wait, since the same request would fail again.
        let ready: bool = tx.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM practice_run WHERE offer=?1)
                OR EXISTS(SELECT 1 FROM practice_run r JOIN queue_job q ON r.job=q.id
                    WHERE r.offer=?1 AND r.attempted=0 AND r.verdict IS NULL
                    AND q.kind='practice' AND q.retired=1 AND q.run='deferred-'||q.id)
                OR EXISTS(SELECT 1 FROM practice_run r JOIN practice_attempt a
                    ON a.offer=r.offer AND a.number=?2-1
                    WHERE r.offer=?1 AND r.verdict IS NOT NULL AND r.verdict<>'passed'
                    AND (r.verdict='evidence_mismatch' OR a.at<=unixepoch()-3600))",
            (id, number as i64),
            |row| row.get(0),
        )?;
        if ready && number <= ATTEMPTS && self.enqueue(&run, Kind::Practice, -1)? {
            tx.execute(
                "INSERT INTO practice_run(offer,job) VALUES(?1,?2)
                 ON CONFLICT(offer) DO UPDATE SET job=excluded.job,attempted=0,verdict=NULL",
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
        if job.run != run_name(id, self.practice_attempts(id)?.len() + 1)
            || !self.practice_ready(id)?
        {
            return Ok(None);
        }
        Ok(Some(Ticket {
            root: self.root.clone(),
            job: job.clone(),
            offer: id,
        }))
    }

    /// An unstarted job lost its last matching practice task. Free the run
    /// name for a new ticket without deleting the offer's earlier attempts.
    pub fn defer_practice(&self, ticket: &Ticket) -> Result<bool, StoreError> {
        if self.practice_ticket(&ticket.job)?.as_ref() != Some(ticket) {
            return Ok(false);
        }
        Ok(self.db.execute(
            "UPDATE queue_job SET retired=1,run='deferred-'||id
             WHERE id=?1 AND retired=0 AND EXISTS(
                SELECT 1 FROM practice_run WHERE job=?1 AND offer=?2 AND attempted=0 AND verdict IS NULL)",
            (ticket.job.id,ticket.offer),
        )?==1)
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

    /// Recheck the running attempt before every subsequent dispatch.
    pub fn practice_in_progress(&self, ticket: &Ticket) -> Result<bool, StoreError> {
        Ok(self.root == ticket.root
            && self.read_next_job()?.as_ref() == Some(&ticket.job)
            && self.practice_ready(ticket.offer)?
            && self
                .db
                .prepare(
                    "SELECT 1 FROM practice_run
                     WHERE offer=?1 AND job=?2 AND attempted=1 AND verdict IS NULL",
                )?
                .exists((ticket.offer, ticket.job.id))?)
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
            || job.run != run_name(id, self.practice_attempts(id)?.len() + 1)
        {
            return Ok(false);
        }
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
        if verdict == Verdict::Passed {
            tx.execute(
                "UPDATE pack_version SET state='practiced'
                 WHERE offer_id=?1 AND state='draft' AND version=(
                    SELECT max(version) FROM pack_version WHERE offer_id=?1
                 )",
                [id],
            )?;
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
    fn practice_and_rejection_follow_the_saved_wording() -> Test {
        use crate::packs::Draft;
        let root = tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        let (id, source) = offer(&store)?;
        let draft = Draft {
            id: "regression",
            title: "Regression",
            version: 1,
            bytes: b"first wording",
            offer_id: Some(id),
        };
        let v1 = store.save_pack(draft)?;
        assert_eq!(v1.state, "draft");
        assert_eq!(v1.review_id, Some(store.pack_proposals()?[0].review));
        assert!(
            store
                .db
                .prepare(
                    "SELECT 1 FROM pack_evidence WHERE pack_id=?1 AND version=1 AND evidence_id=?2"
                )?
                .exists((draft.id, source))?
        );
        let v2 = Draft {
            version: 2,
            bytes: b"second wording",
            ..draft
        };
        assert!(store.save_pack(v2).is_err());
        for (version, result) in [(1, Verdict::EvidenceMismatch), (2, Verdict::Passed)] {
            let job = store.schedule_practice(id)?.ok_or("job")?;
            let ticket = store.practice_ticket(&job)?.ok_or("ticket")?;
            assert!(store.begin_practice(&ticket)?);
            assert!(
                store
                    .save_pack(Draft {
                        version: version + 1,
                        ..v2
                    })
                    .is_err()
            );
            assert!(store.finish_practice(&ticket, result)?);
            if version == 1 {
                store.save_pack(v2)?;
            }
        }
        let versions = store.pack_versions()?;
        assert_eq!(versions[0].state, "practiced");
        assert_eq!(versions[1].state, "draft");
        assert!(store.save_pack(Draft { version: 3, ..v2 }).is_err());
        store.reject_pack(id, "Not applicable", &"".into())?;
        assert!(store.pack_versions()?.iter().all(|v| v.state == "rejected"));
        assert!(store.save_pack(v2).is_err());
        Ok(())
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
    fn an_unmatched_job_releases_its_slot_but_not_its_attempt_history() -> Test {
        let root = tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        let (id, _) = offer(&store)?;
        let first = store.schedule_practice(id)?.ok_or("first")?;
        let ticket = store.practice_ticket(&first)?.ok_or("first ticket")?;
        assert!(store.begin_practice(&ticket)?);
        assert!(!store.defer_practice(&ticket)?);
        assert!(store.finish_practice(&ticket, Verdict::EvidenceMismatch)?);
        let next = store.schedule_practice(id)?.ok_or("next")?;
        let stale = store.practice_ticket(&next)?.ok_or("next ticket")?;
        assert!(store.defer_practice(&stale)?);
        assert!(store.next_job()?.is_none());
        assert_eq!(store.practice_attempts(id)?, [Verdict::EvidenceMismatch]);
        let replacement = store.schedule_practice(id)?.ok_or("replacement")?;
        assert_ne!(next.id, replacement.id);
        assert!(!store.begin_practice(&stale)?);
        let current = store
            .practice_ticket(&replacement)?
            .ok_or("replacement ticket")?;
        assert!(store.defer_practice(&current)?);
        store.queue_control(Control::Clear)?;
        assert!(store.schedule_practice(id)?.is_none());
        Ok(())
    }

    #[test]
    fn practice_dispatch_rechecks_the_running_ticket_without_writes() -> Test {
        let root = tempdir()?;
        let vault = Vault::default();
        let store = Store::open_in(root.path(), &vault)?;
        let (id, _) = offer(&store)?;
        let job = store.schedule_practice(id)?.ok_or("practice")?;
        let ticket = store.practice_ticket(&job)?.ok_or("ticket")?;
        assert!(!store.practice_in_progress(&ticket)?);
        assert!(store.begin_practice(&ticket)?);
        drop(store);

        let store = Store::open_in(root.path(), &vault)?;
        store.db.execute_batch("PRAGMA query_only=ON;")?;
        assert!(store.practice_in_progress(&ticket)?);
        assert!(store.practice_in_progress(&ticket)?);
        let mut wrong = ticket.clone();
        wrong.offer += 1;
        assert!(!store.practice_in_progress(&wrong)?);
        let other = tempdir()?;
        let second = Store::open_in(other.path(), &vault)?;
        let (same_id, _) = offer(&second)?;
        assert_eq!(second.schedule_practice(same_id)?.as_ref(), Some(&job));
        let foreign = second.practice_ticket(&job)?.ok_or("foreign ticket")?;
        assert!(!store.practice_in_progress(&foreign)?);
        store.db.execute_batch("PRAGMA query_only=OFF;")?;
        let active = || store.practice_in_progress(&ticket);
        store.set_collection(false)?;
        assert!(!active()?);
        store.set_collection(true)?;
        store.queue_control(Control::Pause)?;
        assert!(!active()?);
        store.queue_control(Control::Resume)?;
        assert!(active()?);
        store.queue_control(Control::Disable)?;
        assert!(!active()?);
        store.queue_control(Control::Enable)?;
        store
            .db
            .execute("UPDATE queue_settings SET pack_retention=0", [])?;
        assert!(!active()?);
        store.queue_control(Control::Enable)?;
        assert!(store.enqueue("higher", crate::queue::Kind::Consolidate, 1)?);
        assert!(!active()?);
        assert!(store.advance_job(&store.next_job()?.ok_or("higher")?, true)?);
        assert!(active()?);
        store
            .db
            .execute("UPDATE retrospective_review SET guess=1", [])?;
        assert!(!active()?);
        store
            .db
            .execute("UPDATE retrospective_review SET guess=0", [])?;
        assert!(active()?);
        store.queue_control(Control::Clear)?;
        assert!(!active()?);
        assert!(store.practice_attempts(id)?.is_empty());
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
                assert!(!store.practice_in_progress(&ticket)?);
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
        assert!(!store.practice_in_progress(&ticket)?);
        drop(store);

        let store = Store::open_in(root.path(), &vault)?;
        assert_eq!(store.practice_verdict(id)?, Some(Verdict::EvidenceMismatch));
        assert!(!store.save_practice(&job, id, Verdict::Passed)?);
        assert_eq!(
            store.schedule_practice(id)?.ok_or("next attempt")?.run,
            format!("practice-{id}-2")
        );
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

    #[test]
    fn failures_get_a_limited_number_of_new_attempts_and_then_a_newer_review_may_propose() -> Test {
        let root = tempdir()?;
        let vault = Vault::default();
        let store = Store::open_in(root.path(), &vault)?;
        let key = digest(b"check/code.rs");
        let (id, _) = offer(&store)?;
        let first = store.pack_proposals()?[0].review;
        store.save_pack(crate::packs::Draft {
            id: "regression",
            title: "Regression",
            version: 1,
            bytes: b"old wording",
            offer_id: Some(id),
        })?;
        let attempt = |verdict| -> Test<String> {
            let job = store.schedule_practice(id)?.ok_or("practice")?;
            let ticket = store.practice_ticket(&job)?.ok_or("ticket")?;
            assert!(store.begin_practice(&ticket)?);
            assert!(store.finish_practice(&ticket, verdict)?);
            // An old ticket cannot decide a later attempt.
            store.schedule_practice(id)?;
            assert!(!store.finish_practice(&ticket, Verdict::Passed)?);
            Ok(job.run)
        };
        assert_eq!(
            attempt(Verdict::EvidenceMismatch)?,
            format!("practice-{id}")
        );
        assert_eq!(attempt(Verdict::Interrupted)?, format!("practice-{id}-2"));
        // An interrupted request waits before it is sent again.
        assert!(store.schedule_practice(id)?.is_none());
        assert_eq!(
            store.practice_attempts(id)?,
            [Verdict::EvidenceMismatch, Verdict::Interrupted]
        );
        // The next review cannot replace a proposal that still has an attempt.
        {
            let text = "Fix code.rs again.";
            let source = store
                .collect(
                    &store.create_session()?,
                    1,
                    Kind::Correction,
                    text,
                    &"".into(),
                )?
                .ok_or("evidence")?;
            let job = store.schedule_review()?.ok_or("review")?;
            let quotes = vec![Quote {
                id: source,
                quote: text.into(),
            }];
            let finding = Finding {
                cause: "Missed again.".into(),
                quotes,
            };
            assert!(store.save_review(store.review_page(&job, false)?, Some(finding))?);
            assert!(!store.offer_pack(job.id, &key)?);
        }
        store.db.execute("UPDATE practice_attempt SET at=0", [])?;
        assert_eq!(
            attempt(Verdict::EvidenceMismatch)?,
            format!("practice-{id}-3")
        );
        assert_eq!(store.practice_attempts(id)?.len(), ATTEMPTS);
        assert!(store.schedule_practice(id)?.is_none());
        assert!(!store.offer_pack(first, &key)?);
        let newer = store
            .reviews()?
            .iter()
            .map(|r| r.id)
            .max()
            .ok_or("review")?;
        assert!(newer > first && store.offer_pack(newer, &key)?);
        assert!(!store.offer_pack(first, &key)?);
        let [now] = store
            .pack_proposals()?
            .try_into()
            .map_err(|_| "one offer")?;
        assert!(now.id > id && now.review == newer);
        assert!(store.practice_attempts(now.id)?.is_empty());

        // Clearing the queue ends a proposal that waits for its next attempt.
        let job = store.schedule_practice(now.id)?.ok_or("practice")?;
        let ticket = store.practice_ticket(&job)?.ok_or("ticket")?;
        assert!(store.begin_practice(&ticket)?);
        assert!(store.finish_practice(&ticket, Verdict::EvidenceMismatch)?);
        store.queue_control(Control::Clear)?;
        assert!(store.schedule_practice(now.id)?.is_none());

        // Removing the replacement's evidence must not buy the original
        // review another set of attempts.
        store.db.execute(
            "DELETE FROM evidence WHERE id IN
                (SELECT evidence FROM retrospective_source WHERE job=?1)",
            [newer],
        )?;
        assert!(store.pack_proposals()?.is_empty());
        assert!(store.reviews()?.iter().any(|r| r.id == first));
        assert!(!store.offer_pack(first, &key)?);
        Ok(())
    }
}
