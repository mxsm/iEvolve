//! Project-local queue metadata. Each operation uses the store's catalog lock.
use crate::{Store, StoreError};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Settings {
    pub enabled: bool,
    pub paused: bool,
    pub cloud: bool,
    pub pack_retention: bool,
    /// The cloud grant covered project files and tool output from catalog practice.
    pub practice_cloud: bool,
    /// The user approved local program execution for practice in this project.
    pub local_practice: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Consolidate,
    Review,
    Practice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Job {
    pub id: i64,
    pub run: String,
    pub kind: Kind,
    pub priority: i32,
    pub cursor: u32,
}

/// Why an attempt produced nothing to save.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// No complete reply arrived. The job itself may be fine.
    NoReply,
    UnusableReply,
    /// The input is too large or unsafe to send.
    UnsuitableInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Failure {
    pub job: i64,
    pub run: String,
    pub kind: Kind,
    pub attempts: u32,
    pub reason: Reason,
    /// Unix time of the next attempt. None means that the worker gave up.
    pub retry_at: Option<i64>,
}

/// Failures of the job itself before the worker gives up.
const GIVE_UP: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    Enable,
    Disable,
    Pause,
    Resume,
    AllowCloud,
    RevokeCloud,
    Clear,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Consolidate => "consolidate",
            Self::Review => "review",
            Self::Practice => "practice",
        }
    }

    fn parse(name: &str) -> rusqlite::Result<Self> {
        match name {
            "consolidate" => Ok(Self::Consolidate),
            "review" => Ok(Self::Review),
            "practice" => Ok(Self::Practice),
            _ => Err(rusqlite::Error::InvalidQuery),
        }
    }
}

fn validate_run(run: &str) -> Result<(), StoreError> {
    if (1..=128).contains(&run.len())
        && run
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        Ok(())
    } else {
        Err(StoreError::InvalidQueue)
    }
}

impl Store {
    // Keep the optional tables independent of the shared database version.
    fn init_queue(&self) -> Result<(), StoreError> {
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS queue_settings(
                singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
                enabled INTEGER NOT NULL DEFAULT 0 CHECK(enabled IN (0,1)),
                paused INTEGER NOT NULL DEFAULT 0 CHECK(paused IN (0,1) AND paused <= enabled),
                cloud INTEGER NOT NULL DEFAULT 0 CHECK(cloud IN (0,1) AND cloud <= enabled)
            ) STRICT;
            INSERT INTO queue_settings(singleton) VALUES(1) ON CONFLICT(singleton) DO NOTHING;
            CREATE TABLE IF NOT EXISTS queue_job(
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                run TEXT NOT NULL CHECK(length(run) BETWEEN 1 AND 128
                    AND instr(run, char(0)) = 0
                    AND run NOT GLOB '*[^A-Za-z0-9_-]*'),
                kind TEXT NOT NULL CHECK(kind IN ('consolidate','review','practice')),
                priority INTEGER NOT NULL CHECK(priority BETWEEN -2147483648 AND 2147483647),
                cursor INTEGER NOT NULL DEFAULT 0 CHECK(cursor BETWEEN 0 AND 4294967295),
                retired INTEGER NOT NULL DEFAULT 0 CHECK(retired IN (0,1)),
                UNIQUE(kind,run)
            ) STRICT;
            CREATE INDEX IF NOT EXISTS queue_pending ON queue_job(priority DESC,id)
                WHERE retired = 0;
            CREATE TRIGGER IF NOT EXISTS review_session_split AFTER INSERT ON queue_job
            WHEN NEW.kind='review' BEGIN
                UPDATE session SET evaluation_split='practice' WHERE id=NEW.run;
            END;
            CREATE TABLE IF NOT EXISTS queue_failure(
                job INTEGER PRIMARY KEY REFERENCES queue_job(id),
                attempts INTEGER NOT NULL CHECK(attempts > 0),
                own INTEGER NOT NULL CHECK(own BETWEEN 0 AND attempts),
                reason TEXT NOT NULL
                    CHECK(reason IN ('no_reply','unusable_reply','unsuitable_input')),
                retry_at INTEGER
            ) STRICT;",
        )?;
        // Preserve the scope of each earlier grant. A missing column means
        // the user has never been asked about that permission.
        let mut column = self
            .db
            .prepare("SELECT 1 FROM pragma_table_info('queue_settings') WHERE name=?1")?;
        if !column.exists(["pack_retention"])? {
            self.db.execute_batch(
                "ALTER TABLE queue_settings ADD COLUMN pack_retention INTEGER NOT NULL
                 DEFAULT 0 CHECK(pack_retention IN (0,1) AND pack_retention <= enabled);",
            )?;
        }
        if !column.exists(["practice_cloud"])? {
            self.db.execute_batch(
                "ALTER TABLE queue_settings ADD COLUMN practice_cloud INTEGER NOT NULL
                 DEFAULT 0 CHECK(practice_cloud IN (0,1) AND practice_cloud <= cloud);",
            )?;
        }
        if !column.exists(["local_practice"])? {
            self.db.execute_batch(
                "ALTER TABLE queue_settings ADD COLUMN local_practice INTEGER NOT NULL
                 DEFAULT 0 CHECK(local_practice IN (0,1));
                 CREATE TRIGGER clear_local_practice AFTER UPDATE OF enabled ON queue_settings
                 WHEN NEW.enabled=0 BEGIN
                    UPDATE queue_settings SET local_practice=0;
                 END;",
            )?;
        }
        Ok(())
    }

    pub fn queue_settings(&self) -> Result<Settings, StoreError> {
        self.init_queue()?;
        Ok(self.db.query_row(
            "SELECT enabled,paused,cloud,pack_retention,practice_cloud,local_practice
             FROM queue_settings WHERE singleton = 1",
            [],
            |row| {
                Ok(Settings {
                    enabled: row.get(0)?,
                    paused: row.get(1)?,
                    cloud: row.get(2)?,
                    pack_retention: row.get(3)?,
                    practice_cloud: row.get(4)?,
                    local_practice: row.get(5)?,
                })
            },
        )?)
    }

    pub fn queue_control(&self, control: Control) -> Result<(), StoreError> {
        self.init_queue()?;
        let sql = match control {
            Control::Enable => {
                "UPDATE queue_settings SET enabled=1,pack_retention=1,local_practice=1"
            }
            Control::Disable => {
                "UPDATE queue_settings SET enabled=0,paused=0,cloud=0,pack_retention=0,practice_cloud=0"
            }
            Control::Pause => "UPDATE queue_settings SET paused=enabled",
            Control::Resume => "UPDATE queue_settings SET paused=0",
            Control::AllowCloud => {
                "UPDATE queue_settings SET cloud=1,practice_cloud=1 WHERE enabled=1"
            }
            Control::RevokeCloud => "UPDATE queue_settings SET cloud=0,practice_cloud=0",
            // Keep the unique run keys so a later scan cannot recreate cleared work.
            Control::Clear => "UPDATE queue_job SET retired=1 WHERE retired=0",
        };
        if self.db.execute(sql, [])? == 0 && control == Control::AllowCloud {
            return Err(StoreError::InvalidQueue);
        }
        if control == Control::Clear {
            self.db.execute("DELETE FROM queue_failure", [])?;
            self.clear_practice()?;
        }
        Ok(())
    }

    pub fn enqueue(&self, run: &str, kind: Kind, priority: i32) -> Result<bool, StoreError> {
        validate_run(run)?;
        if kind == Kind::Review && self.is_holdout_session(run)? {
            return Ok(false);
        }
        self.init_queue()?;
        Ok(self.db.execute(
            "INSERT INTO queue_job(run,kind,priority)
             SELECT ?1,?2,?3 FROM queue_settings WHERE enabled=1
             ON CONFLICT(kind,run) DO NOTHING",
            rusqlite::params![run, kind.name(), priority],
        )? == 1)
    }

    pub fn pending(&self) -> Result<Vec<Job>, StoreError> {
        self.init_queue()?;
        self.jobs(-1, true)
    }

    /// The first job that is not waiting after a failure.
    pub fn next_job(&self) -> Result<Option<Job>, StoreError> {
        self.init_queue()?;
        self.read_next_job()
    }

    /// Dispatch checks on an existing queue must not initialize or migrate it.
    pub(crate) fn read_next_job(&self) -> Result<Option<Job>, StoreError> {
        Ok(self.jobs(1, false)?.pop())
    }

    fn jobs(&self, limit: i64, waiting: bool) -> Result<Vec<Job>, StoreError> {
        let mut statement = self.db.prepare(
            "SELECT id,run,kind,priority,cursor FROM queue_job
             WHERE retired=0 AND (?2 OR NOT EXISTS(
                SELECT 1 FROM queue_failure WHERE job=queue_job.id AND retry_at>unixepoch()))
             ORDER BY priority DESC,id LIMIT ?1",
        )?;
        let jobs = statement
            .query_map((limit, waiting), |row| {
                Ok(Job {
                    id: row.get(0)?,
                    run: row.get(1)?,
                    kind: Kind::parse(&row.get::<_, String>(2)?)?,
                    priority: row.get(3)?,
                    cursor: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for job in &jobs {
            validate_run(&job.run)?;
        }
        Ok(jobs)
    }

    /// A running step may checkpoint once after pause or disable. Clear and
    /// completion both retire its ID, so a late worker cannot revive the job.
    pub fn advance_job(&self, job: &Job, done: bool) -> Result<bool, StoreError> {
        validate_run(&job.run)?;
        self.init_queue()?;
        let advanced = self.db.execute(
            "UPDATE queue_job SET retired=?1, cursor=CASE WHEN ?1 THEN cursor ELSE cursor+1 END
             WHERE id=?2 AND cursor=?3 AND retired=0 AND run=?4 AND kind=?5 AND priority=?6",
            rusqlite::params![
                done,
                job.id,
                job.cursor,
                job.run,
                job.kind.name(),
                job.priority
            ],
        )? == 1;
        if advanced {
            self.db
                .execute("DELETE FROM queue_failure WHERE job=?1", [job.id])?;
        }
        Ok(advanced)
    }

    /// Let other jobs go first after a failed attempt. The wait doubles from
    /// ten minutes to about five hours. Give up on a job that keeps failing
    /// for its own reasons, but not because the provider was out of reach.
    pub fn fail_job(&self, job: &Job, reason: Reason) -> Result<bool, StoreError> {
        self.init_queue()?;
        let tx = self.db.unchecked_transaction()?;
        let (attempts, own) = tx
            .query_row(
                "SELECT attempts,own FROM queue_failure WHERE job=?1",
                [job.id],
                |row| Ok((row.get::<_, u32>(0)?, row.get::<_, u32>(1)?)),
            )
            .optional()?
            .unwrap_or_default();
        let attempts = attempts.saturating_add(1);
        let own = own + u32::from(reason != Reason::NoReply);
        let last = own >= GIVE_UP;
        if last {
            if !self.advance_job(job, true)? {
                return Ok(false);
            }
        } else if !self.pending()?.contains(job) {
            return Ok(false);
        }
        let wait = (!last).then(|| 600i64 << (attempts - 1).min(5));
        let name = serde_json::to_value(reason).map_err(|_| StoreError::Corrupt)?;
        tx.execute(
            "INSERT INTO queue_failure(job,attempts,own,reason,retry_at)
             VALUES(?1,?2,?3,?4,unixepoch()+?5)
             ON CONFLICT(job) DO UPDATE SET attempts=excluded.attempts,own=excluded.own,
                reason=excluded.reason,retry_at=excluded.retry_at",
            rusqlite::params![job.id, attempts, own, name.as_str(), wait],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Jobs that wait after a failure or were given up, newest first.
    pub fn failures(&self) -> Result<Vec<Failure>, StoreError> {
        self.init_queue()?;
        let mut statement = self.db.prepare(
            "SELECT q.id,q.run,q.kind,f.attempts,f.reason,f.retry_at
             FROM queue_failure f JOIN queue_job q ON q.id=f.job
             WHERE q.retired=0 OR f.retry_at IS NULL ORDER BY q.id DESC LIMIT 20",
        )?;
        let mut rows = statement.query([])?;
        let mut failures = Vec::new();
        while let Some(row) = rows.next()? {
            failures.push(Failure {
                job: row.get(0)?,
                run: row.get(1)?,
                kind: Kind::parse(&row.get::<_, String>(2)?)?,
                attempts: row.get(3)?,
                reason: serde_json::from_value(row.get::<_, String>(4)?.into())
                    .map_err(|_| StoreError::Corrupt)?,
                retry_at: row.get(5)?,
            });
        }
        Ok(failures)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Vault;
    use tempfile::tempdir;

    type Test = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn earlier_queue_consent_does_not_extend_evidence_retention() -> Test {
        let dir = tempdir()?;
        let store = Store::open_in(dir.path(), &Vault::default())?;
        store.db.execute_batch(
            "CREATE TABLE queue_settings(singleton INTEGER PRIMARY KEY, enabled INTEGER,
                paused INTEGER, cloud INTEGER) STRICT;
             INSERT INTO queue_settings VALUES(1,1,0,0);",
        )?;
        assert!(store.queue_settings()?.enabled);
        assert!(!store.queue_settings()?.pack_retention);
        store.queue_control(Control::Pause)?;
        store.queue_control(Control::Resume)?;
        assert!(!store.queue_settings()?.pack_retention);
        store.queue_control(Control::Enable)?;
        assert!(store.queue_settings()?.pack_retention);
        Ok(())
    }

    #[test]
    fn earlier_cloud_consent_excludes_catalog_practice_until_a_fresh_grant() -> Test {
        let dir = tempdir()?;
        let vault = Vault::default();
        let store = Store::open_in(dir.path(), &vault)?;
        store.db.execute_batch(
            "CREATE TABLE queue_settings(singleton INTEGER PRIMARY KEY, enabled INTEGER,
                paused INTEGER, cloud INTEGER, pack_retention INTEGER) STRICT;
             INSERT INTO queue_settings VALUES(1,1,0,1,1);",
        )?;
        let earlier = Settings {
            enabled: true,
            cloud: true,
            pack_retention: true,
            ..Default::default()
        };
        assert_eq!(store.queue_settings()?, earlier);
        store.queue_control(Control::Pause)?;
        store.queue_control(Control::Resume)?;
        store.queue_control(Control::Enable)?;
        let earlier = Settings {
            local_practice: true,
            ..earlier
        };
        drop(store);

        let store = Store::open_in(dir.path(), &vault)?;
        assert_eq!(store.queue_settings()?, earlier);
        store.queue_control(Control::AllowCloud)?;
        assert_eq!(
            store.queue_settings()?,
            Settings {
                practice_cloud: true,
                ..earlier
            }
        );
        Ok(())
    }

    #[test]
    fn previous_learning_grants_do_not_start_local_programs() -> Test {
        let dir = tempdir()?;
        let vault = Vault::default();
        let store = Store::open_in(dir.path(), &vault)?;
        store.db.execute_batch(
            "CREATE TABLE queue_settings(singleton INTEGER PRIMARY KEY, enabled INTEGER,
                paused INTEGER, cloud INTEGER, pack_retention INTEGER, practice_cloud INTEGER) STRICT;
             INSERT INTO queue_settings VALUES(1,1,0,1,1,1);",
        )?;
        let before = store.queue_settings()?;
        assert!(before.enabled && before.practice_cloud);
        assert!(!before.local_practice);
        store.queue_control(Control::Pause)?;
        store.queue_control(Control::Resume)?;
        store.queue_control(Control::AllowCloud)?;
        assert_eq!(store.queue_settings()?, before);
        store.queue_control(Control::Enable)?;
        drop(store);
        let store = Store::open_in(dir.path(), &vault)?;
        assert!(store.queue_settings()?.local_practice);
        // An older client can still turn learning off and back on.
        store.db.execute_batch(
            "UPDATE queue_settings SET enabled=0; UPDATE queue_settings SET enabled=1;",
        )?;
        assert!(!store.queue_settings()?.local_practice);
        Ok(())
    }

    #[test]
    fn queue_consent_and_in_flight_checkpoints_are_project_local() -> Test {
        let root = tempdir()?;
        let other = tempdir()?;
        let vault = Vault::default();
        let store = Store::open_in(root.path(), &vault)?;
        let version = |s: &Store| {
            s.db.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))
        };
        let original = version(&store)?;
        assert_eq!(store.queue_settings()?, Settings::default());
        assert!(!store.enqueue("first", Kind::Review, 0)?);
        assert!(matches!(
            store.queue_control(Control::AllowCloud),
            Err(StoreError::InvalidQueue)
        ));
        store.queue_control(Control::Enable)?;
        assert!(store.enqueue("first", Kind::Review, 0)?);
        let first = store.pending()?.pop().ok_or("first")?;
        store.queue_control(Control::AllowCloud)?;
        store.queue_control(Control::Pause)?;
        assert!(store.advance_job(&first, false)?);
        assert!(store.enqueue("next", Kind::Practice, 1)?);
        drop(store);
        let store = Store::open_in(root.path(), &vault)?;
        assert_eq!(version(&store)?, original);
        assert_eq!(
            store.queue_settings()?,
            Settings {
                enabled: true,
                paused: true,
                cloud: true,
                pack_retention: true,
                practice_cloud: true,
                local_practice: true,
            }
        );
        let separate = Store::open_in(other.path(), &vault)?;
        assert_eq!(separate.queue_settings()?, Settings::default());
        assert!(separate.pending()?.is_empty());
        store.queue_control(Control::Resume)?;
        store.queue_control(Control::RevokeCloud)?;
        assert_eq!(
            store.queue_settings()?,
            Settings {
                enabled: true,
                pack_retention: true,
                local_practice: true,
                ..Default::default()
            }
        );
        store.queue_control(Control::AllowCloud)?;
        let jobs = store.pending()?;
        assert_eq!(jobs[1].cursor, 1);
        store.queue_control(Control::Disable)?;
        assert_eq!(store.queue_settings()?, Settings::default());
        assert!(store.advance_job(&jobs[1], true)?);
        assert!(!store.enqueue("other", Kind::Practice, 1)?);
        store.queue_control(Control::Enable)?;
        assert!(!store.queue_settings()?.cloud);
        assert_eq!(store.pending()?, jobs[..1]);
        Ok(())
    }

    #[test]
    fn ordered_unique_jobs_reject_stale_cursors_and_keep_tombstones() -> Test {
        let dir = tempdir()?;
        let vault = Vault::default();
        let store = Store::open_in(dir.path(), &vault)?;
        store.queue_control(Control::Enable)?;
        assert!(store.enqueue("run", Kind::Consolidate, i32::MIN)?);
        assert!(store.enqueue("run", Kind::Review, i32::MAX)?);
        assert!(store.enqueue("later", Kind::Practice, i32::MAX)?);
        assert!(!store.enqueue("run", Kind::Consolidate, i32::MAX)?);
        let before = store.pending()?;
        assert_eq!(
            before.iter().map(|j| j.kind).collect::<Vec<_>>(),
            [Kind::Review, Kind::Practice, Kind::Consolidate]
        );
        assert!(before[2].id < before[0].id && before[0].id < before[1].id);
        assert_eq!(before[2].priority, i32::MIN);
        assert!(store.advance_job(&before[0], false)?);
        assert!(!store.advance_job(&before[0], true)?);
        drop(store);
        let store = Store::open_in(dir.path(), &vault)?;
        let updated = store.pending()?;
        assert_eq!(
            updated[0],
            Job {
                cursor: 1,
                ..before[0].clone()
            }
        );
        assert!(store.advance_job(&updated[0], true)?);
        assert!(!store.advance_job(&updated[0], false)?);
        assert_eq!(store.pending()?, before[1..]);
        store.queue_control(Control::Clear)?;
        assert!(!store.advance_job(&before[1], false)?);
        drop(store);
        let store = Store::open_in(dir.path(), &vault)?;
        assert!(store.pending()?.is_empty());
        for job in &before {
            assert!(!store.enqueue(&job.run, job.kind, 0)?);
        }
        assert!(store.enqueue("run", Kind::Practice, 1)?);
        assert!(store.pending()?[0].id > before[1].id);
        Ok(())
    }

    #[test]
    fn a_failing_job_waits_behind_others_and_is_given_up_with_a_reason() -> Test {
        let dir = tempdir()?;
        let vault = Vault::default();
        let store = Store::open_in(dir.path(), &vault)?;
        store.queue_control(Control::Enable)?;
        store.enqueue("bad", Kind::Review, 2)?;
        store.enqueue("good", Kind::Consolidate, 1)?;
        let [bad, good] = store.pending()?.try_into().map_err(|_| "two jobs")?;
        let later = || store.db.execute("UPDATE queue_failure SET retry_at=0", []);
        assert!(store.failures()?.is_empty());

        // An unreachable provider delays the job, however often it happens.
        for attempt in 1..=8 {
            assert_eq!(store.next_job()?.as_ref(), Some(&bad));
            assert!(store.fail_job(&bad, Reason::NoReply)?);
            assert_eq!(store.next_job()?.as_ref(), Some(&good));
            let wait: i64 =
                store
                    .db
                    .query_row("SELECT retry_at-unixepoch() FROM queue_failure", [], |r| {
                        r.get(0)
                    })?;
            let expected = 600 * (1 << (attempt - 1).min(5));
            assert!((expected - 5..=expected).contains(&wait), "{wait}");
            later()?;
        }
        // Progress starts a clean count.
        assert!(store.advance_job(&bad, false)?);
        assert!(store.failures()?.is_empty());
        let stale = bad.clone();
        let bad = store.next_job()?.ok_or("next checkpoint")?;
        assert!(!store.fail_job(&stale, Reason::UnusableReply)?);

        for reason in [
            Reason::UnusableReply,
            Reason::NoReply,
            Reason::UnsuitableInput,
        ] {
            assert!(store.fail_job(&bad, reason)?);
            assert_eq!(store.pending()?.len(), 2);
            later()?;
        }
        assert!(store.fail_job(&bad, Reason::UnusableReply)?);
        assert!(!store.fail_job(&bad, Reason::UnusableReply)?);
        drop(store);
        let store = Store::open_in(dir.path(), &vault)?;
        assert_eq!(store.pending()?, std::slice::from_ref(&good));
        let [failure] = store.failures()?.try_into().map_err(|_| "one failure")?;
        assert_eq!(
            (failure.run.as_str(), failure.attempts, failure.reason),
            ("bad", 4, Reason::UnusableReply)
        );
        assert_eq!(failure.retry_at, None);
        assert!(!store.enqueue("bad", Kind::Review, 2)?);
        store.queue_control(Control::Clear)?;
        assert!(store.failures()?.is_empty());
        Ok(())
    }

    #[test]
    fn queue_accepts_only_bounded_run_identifiers() -> Test {
        let dir = tempdir()?;
        let store = Store::open_in(dir.path(), &Vault::default())?;
        store.queue_control(Control::Enable)?;
        for bad in [
            "",
            "a/b",
            r"a\b",
            "..",
            "file.txt",
            "a\0b",
            " a",
            "中文",
            &"b".repeat(129),
        ] {
            assert!(matches!(
                store.enqueue(bad, Kind::Review, 1),
                Err(StoreError::InvalidQueue)
            ));
        }
        assert!(store.pending()?.is_empty());
        assert!(store.enqueue(&"Aa_9-123".repeat(16), Kind::Consolidate, -4)?);
        Ok(())
    }
}
