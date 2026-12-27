use crate::{
    Store, StoreError,
    evidence::{Evidence, Kind as Source},
    queue::{Job, Kind},
};

use rusqlite::{OptionalExtension, params};
use std::collections::BTreeSet;

/// How often a round shows one piece of evidence. This bounds its model calls.
const SHOWINGS: i64 = 2;

impl Store {
    pub(super) fn init_consolidation_input(&self) -> Result<(), StoreError> {
        self.queue_settings()?;
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS consolidation_input(
                 job INTEGER NOT NULL REFERENCES queue_job(id),
                 evidence INTEGER NOT NULL UNIQUE REFERENCES evidence(id) ON DELETE CASCADE,
                 PRIMARY KEY(job,evidence)
             ) STRICT;
             CREATE TRIGGER IF NOT EXISTS consolidation_session_split AFTER INSERT ON consolidation_input
             BEGIN
                 UPDATE session SET evaluation_split='practice'
                 WHERE id=(SELECT session FROM evidence WHERE id=NEW.evidence);
             END;
             CREATE TRIGGER IF NOT EXISTS consolidation_empty AFTER DELETE ON consolidation_input
             WHEN NOT EXISTS(SELECT 1 FROM consolidation_input WHERE job=OLD.job)
             BEGIN
                 UPDATE queue_job SET retired=1 WHERE id=OLD.job;
             END;
             CREATE TABLE IF NOT EXISTS consolidation_seen(
                 evidence INTEGER PRIMARY KEY REFERENCES evidence(id) ON DELETE CASCADE,
                 shown INTEGER NOT NULL CHECK(shown > 0)
             ) STRICT;",
        )?;
        Ok(())
    }

    fn can_consolidate(&self) -> Result<bool, StoreError> {
        if !self.collecting()? {
            return Ok(false);
        }
        self.init_consolidation_input()?;
        Ok(self
            .db
            .prepare("SELECT 1 FROM queue_settings WHERE enabled=1 AND paused=0")?
            .exists([])?)
    }

    /// A manual request bypasses the batching threshold only. Finish interrupted
    /// rounds before assigning any new evidence, even if more has arrived. A
    /// round that waits after a failure does not hold back the next one.
    pub fn schedule_consolidation(&self, manual: bool) -> Result<Option<Job>, StoreError> {
        if !self.can_consolidate()? {
            return Ok(None);
        }
        // The evidence that a round still had to read may have been deleted.
        self.db.execute(
            "UPDATE queue_job SET retired=1 WHERE retired=0 AND kind='consolidate'
               AND EXISTS(SELECT 1 FROM consolidation_input WHERE job=queue_job.id)
               AND NOT EXISTS(SELECT 1 FROM consolidation_input i WHERE job=queue_job.id
                   AND NOT EXISTS(SELECT 1 FROM consolidation_seen s
                       WHERE s.evidence=i.evidence AND s.shown>=?1))",
            [SHOWINGS],
        )?;
        let pending = self
            .db
            .query_row(
                "SELECT id,run,priority,cursor FROM queue_job q
             WHERE retired=0 AND kind='consolidate'
               AND EXISTS(SELECT 1 FROM consolidation_input WHERE job=q.id)
               AND NOT EXISTS(SELECT 1 FROM queue_failure WHERE job=q.id AND retry_at>unixepoch())
             ORDER BY priority DESC,id LIMIT 1",
                [],
                |row| {
                    Ok(Job {
                        id: row.get(0)?,
                        run: row.get(1)?,
                        kind: Kind::Consolidate,
                        priority: row.get(2)?,
                        cursor: row.get(3)?,
                    })
                },
            )
            .optional()?;
        if pending.is_some() {
            return Ok(pending);
        }

        // Keep assignments for completed and cleared jobs until evidence expires.
        // Select only IDs here so the scheduler never opens unassigned files.
        let tx = self.db.unchecked_transaction()?;
        let ids = tx
            .prepare(
                "WITH fresh AS (
                 SELECT id,session,collected_at,
                    CASE WHEN important THEN 0 WHEN EXISTS(
                        SELECT 1 FROM evidence_link l JOIN memory m ON m.id=l.memory_id
                        WHERE l.evidence_id=e.id AND m.status='conflict'
                    ) THEN 1 ELSE 2 END AS rank
                 FROM evidence e
                 WHERE NOT EXISTS(SELECT 1 FROM consolidation_input WHERE evidence=e.id)
                   AND NOT EXISTS(SELECT 1 FROM session WHERE id=e.session AND evaluation_split='holdout')
             ), chosen AS (
                 SELECT session FROM fresh GROUP BY session ORDER BY min(rank),min(id) LIMIT 10
             )
             SELECT id FROM fresh WHERE session IN chosen AND
                (?1 OR (SELECT count(DISTINCT session)>=5 OR min(collected_at)<=unixepoch()-86400
                        FROM fresh))
             ORDER BY rank,id LIMIT 32",
            )?
            .query_map([manual], |row| row.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let Some(first) = ids.first() else {
            return Ok(None);
        };
        let run = format!("round-{first}");
        let priority = 1;
        if !self.enqueue(&run, Kind::Consolidate, priority)? {
            return Err(StoreError::InvalidQueue);
        }
        let id = tx.last_insert_rowid();
        for evidence in ids {
            tx.execute(
                "INSERT INTO consolidation_input(job,evidence) VALUES(?1,?2)",
                [id, evidence],
            )?;
        }
        tx.commit()?;
        Ok(Some(Job {
            id,
            run,
            kind: Kind::Consolidate,
            priority,
            cursor: 0,
        }))
    }

    /// Take the cited evidence out of the round. Show the rest once more, since
    /// it may be about another topic. Without a suggestion, the page is done.
    /// Returns true if nothing is left to read.
    pub(super) fn mark_shown(
        &self,
        job: &Job,
        shown: &[i64],
        cited: &BTreeSet<i64>,
    ) -> Result<bool, StoreError> {
        for id in shown {
            let count = if cited.is_empty() || cited.contains(id) {
                SHOWINGS
            } else {
                1
            };
            self.db.execute(
                "INSERT INTO consolidation_seen(evidence,shown) VALUES(?1,?2)
                 ON CONFLICT(evidence) DO UPDATE SET shown=shown+excluded.shown",
                [*id, count],
            )?;
        }
        Ok(self.consolidation_input(job)?.is_empty())
    }

    /// Read only the current checkpoint. Resolve sealed content one item at a
    /// time and keep only the bounded excerpt from each item.
    pub fn consolidation_input(&self, job: &Job) -> Result<Vec<Evidence>, StoreError> {
        self.read_input(job, |_, text| text.chars().take(1500).collect())
    }

    pub(super) fn read_input(
        &self,
        job: &Job,
        shorten: impl Fn(Source, &str) -> String,
    ) -> Result<Vec<Evidence>, StoreError> {
        if job.kind != Kind::Consolidate || !self.can_consolidate()? {
            return Ok(vec![]);
        }
        let mut statement = self.db.prepare(
            "SELECT e.id,e.session,e.sequence,e.collected_at,e.kind,e.source,e.important,e.body,e.file
             FROM consolidation_input i JOIN evidence e ON e.id=i.evidence
             JOIN queue_job q ON q.id=i.job
             WHERE q.id=?1 AND q.run=?2 AND q.priority=?3 AND q.cursor=?4
               AND q.kind='consolidate' AND q.retired=0
               AND NOT EXISTS(SELECT 1 FROM session WHERE id=e.session AND evaluation_split='holdout')
               AND NOT EXISTS(SELECT 1 FROM consolidation_seen WHERE evidence=e.id AND shown>=?5)
             ORDER BY i.rowid LIMIT 32",
        )?;
        let mut rows =
            statement.query(params![job.id, job.run, job.priority, job.cursor, SHOWINGS])?;
        let mut result = Vec::new();
        while let Some(row) = rows.next()? {
            let mut evidence = self.evidence_row(row)?;
            evidence.text = shorten(evidence.kind, &evidence.text);
            result.push(evidence);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{memory::Draft, queue::Control, tests::Vault};
    use secrecy::SecretString;
    use std::collections::HashSet;
    use tempfile::tempdir;

    type Test = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn automatic_rounds_need_five_distinct_sessions_or_a_day_of_pending_evidence() -> Test {
        let root = tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        store.queue_control(Control::Enable)?;
        store.set_collection(true)?;
        let key = SecretString::from("");
        for _ in 0..4 {
            let session = store.create_session()?;
            for seq in 0..2 {
                store.collect(&session, seq, Source::Goal, "task", &key)?;
            }
        }
        assert_eq!(store.schedule_consolidation(false)?, None);
        let session = store.create_session()?;
        store.collect(&session, 1, Source::Correction, "keep the order", &key)?;
        let first = store
            .schedule_consolidation(false)?
            .ok_or("five sessions")?;
        assert_eq!(first.kind, Kind::Consolidate);
        assert_eq!(store.consolidation_input(&first)?.len(), 9);
        assert!(store.advance_job(&first, true)?);
        assert_eq!(store.schedule_consolidation(true)?, None);
        store.db.execute(
            "INSERT INTO evidence(session,sequence,kind,source,collected_at,body)
             VALUES(?1,2,'goal','user',unixepoch()-86401,'older')",
            [&session],
        )?;
        let second = store.schedule_consolidation(false)?.ok_or("day old")?;
        assert_ne!(first.run, second.run);
        assert_eq!(store.consolidation_input(&second)?[0].text, "older");
        assert!(store.advance_job(&second, true)?);
        store.collect(&session, 3, Source::Goal, "fresh", &key)?;
        assert_eq!(store.schedule_consolidation(false)?, None);
        for _ in 0..10 {
            store.collect(&store.create_session()?, 1, Source::Goal, "fresh", &key)?;
        }
        let third = store.schedule_consolidation(false)?.ok_or("ten sessions")?;
        assert_eq!(store.consolidation_input(&third)?.len(), 10);
        assert!(store.advance_job(&third, true)?);
        assert_eq!(store.schedule_consolidation(false)?, None);
        Ok(())
    }

    #[test]
    fn manual_round_resumes_only_its_assigned_rows_under_current_consent() -> Test {
        let root = tempdir()?;
        let other = tempdir()?;
        let vault = Vault::default();
        let store = Store::open_in(root.path(), &vault)?;
        let key = SecretString::from("");
        let session = store.create_session()?;
        store.set_collection(true)?;
        store.collect(&session, 1, Source::Repair, &"字".repeat(4200), &key)?;
        assert_eq!(store.schedule_consolidation(true)?, None);
        store.queue_control(Control::Enable)?;
        let job = store.schedule_consolidation(true)?.ok_or("manual")?;
        let rows = store.consolidation_input(&job)?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text, "字".repeat(1500));
        assert!(store.advance_job(&job, false)?);
        store.collect(&session, 2, Source::Goal, "next", &key)?;
        drop(store);
        let store = Store::open_in(root.path(), &vault)?;
        let resumed = store.schedule_consolidation(false)?.ok_or("pending")?;
        assert_eq!((resumed.id, resumed.cursor), (job.id, 1));
        assert!(store.consolidation_input(&job)?.is_empty());
        assert_eq!(store.consolidation_input(&resumed)?, rows);
        let separate = Store::open_in(other.path(), &vault)?;
        separate.queue_control(Control::Enable)?;
        separate.set_collection(true)?;
        assert!(separate.consolidation_input(&resumed)?.is_empty());
        assert_eq!(separate.schedule_consolidation(true)?, None);
        store.set_collection(false)?;
        assert_eq!(store.schedule_consolidation(true)?, None);
        assert!(store.consolidation_input(&resumed)?.is_empty());
        store.set_collection(true)?;
        for control in [Control::Pause, Control::Disable] {
            store.queue_control(control)?;
            assert_eq!(store.schedule_consolidation(true)?, None);
            assert!(store.consolidation_input(&resumed)?.is_empty());
            store.queue_control(Control::Enable)?;
            store.queue_control(Control::Resume)?;
        }
        store.queue_control(Control::Clear)?;
        assert!(store.consolidation_input(&resumed)?.is_empty());
        let next = store.schedule_consolidation(true)?.ok_or("fresh")?;
        let rows = store.consolidation_input(&next)?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text, "next");
        Ok(())
    }

    #[test]
    fn rounds_bound_sessions_and_rows_and_prefer_important_or_conflicting_input() -> Test {
        let root = tempdir()?;
        let store = Store::open_in(root.path(), &Vault::default())?;
        store.queue_control(Control::Enable)?;
        store.set_collection(true)?;
        let key = SecretString::from("");
        for _ in 0..11 {
            let session = store.create_session()?;
            for seq in 0..4 {
                store.collect(&session, seq, Source::Goal, "ordinary", &key)?;
            }
        }
        let session = store.create_session()?;
        let conflict = store
            .collect(&session, 1, Source::Requirement, "tabs", &key)?
            .ok_or("requirement")?;
        let draft = |text: &str| Draft {
            topic: "format".into(),
            text: text.into(),
            scope: "project".into(),
            cues: vec!["indent".into()],
        };
        store.remember(draft("spaces"), &key)?;
        let rival = store.from_evidence(conflict, draft("tabs"), &key)?;
        store.confirm_memory(rival)?;
        for kind in [Source::Correction, Source::Repair, Source::Edit] {
            store.collect(&session, 2, kind, "important", &key)?;
        }
        let job = store.schedule_consolidation(false)?.ok_or("first")?;
        let rows = store.consolidation_input(&job)?;
        assert_eq!(rows.len(), 32);
        assert!(rows[..3].iter().all(|row| row.important));
        assert_eq!(rows[3].id, conflict);
        assert!(
            rows.iter()
                .map(|row| &row.session)
                .collect::<HashSet<_>>()
                .len()
                <= 10
        );
        assert!(store.advance_job(&job, true)?);
        let next = store.schedule_consolidation(true)?.ok_or("overflow")?;
        let rest = store.consolidation_input(&next)?;
        assert_eq!(rest.len(), 16);
        assert_eq!(
            rows.iter()
                .chain(&rest)
                .map(|row| row.id)
                .collect::<HashSet<_>>()
                .len(),
            48
        );
        assert!(store.advance_job(&next, true)?);
        assert_eq!(store.schedule_consolidation(true)?, None);
        Ok(())
    }
}
