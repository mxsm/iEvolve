//! Project-local queue metadata. Each operation uses the store's catalog lock.
use crate::{Store, StoreError};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Settings {
    pub enabled: bool,
    pub paused: bool,
    pub cloud: bool,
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
                WHERE retired = 0;",
        )?;
        Ok(())
    }

    pub fn queue_settings(&self) -> Result<Settings, StoreError> {
        self.init_queue()?;
        Ok(self.db.query_row(
            "SELECT enabled,paused,cloud FROM queue_settings WHERE singleton = 1",
            [],
            |row| {
                Ok(Settings {
                    enabled: row.get(0)?,
                    paused: row.get(1)?,
                    cloud: row.get(2)?,
                })
            },
        )?)
    }

    pub fn queue_control(&self, control: Control) -> Result<(), StoreError> {
        self.init_queue()?;
        let sql = match control {
            Control::Enable => "UPDATE queue_settings SET enabled=1",
            Control::Disable => "UPDATE queue_settings SET enabled=0,paused=0,cloud=0",
            Control::Pause => "UPDATE queue_settings SET paused=enabled",
            Control::Resume => "UPDATE queue_settings SET paused=0",
            Control::AllowCloud => "UPDATE queue_settings SET cloud=1 WHERE enabled=1",
            Control::RevokeCloud => "UPDATE queue_settings SET cloud=0",
            // Keep the unique run keys so a later scan cannot recreate cleared work.
            Control::Clear => "UPDATE queue_job SET retired=1 WHERE retired=0",
        };
        if self.db.execute(sql, [])? == 0 && control == Control::AllowCloud {
            return Err(StoreError::InvalidQueue);
        }
        Ok(())
    }

    pub fn enqueue(&self, run: &str, kind: Kind, priority: i32) -> Result<bool, StoreError> {
        validate_run(run)?;
        self.init_queue()?;
        Ok(self.db.execute(
            "INSERT INTO queue_job(run,kind,priority)
             SELECT ?1,?2,?3 FROM queue_settings WHERE enabled=1
             ON CONFLICT(kind,run) DO NOTHING",
            rusqlite::params![run, kind.name(), priority],
        )? == 1)
    }

    pub fn pending(&self) -> Result<Vec<Job>, StoreError> {
        self.jobs(-1)
    }

    pub fn next_job(&self) -> Result<Option<Job>, StoreError> {
        Ok(self.jobs(1)?.pop())
    }

    fn jobs(&self, limit: i64) -> Result<Vec<Job>, StoreError> {
        self.init_queue()?;
        let mut statement = self.db.prepare(
            "SELECT id,run,kind,priority,cursor FROM queue_job
             WHERE retired=0 ORDER BY priority DESC,id LIMIT ?1",
        )?;
        let jobs = statement
            .query_map([limit], |row| {
                let kind = match row.get::<_, String>(2)?.as_str() {
                    "consolidate" => Kind::Consolidate,
                    "review" => Kind::Review,
                    "practice" => Kind::Practice,
                    _ => return Err(rusqlite::Error::InvalidQuery),
                };
                Ok(Job {
                    id: row.get(0)?,
                    run: row.get(1)?,
                    kind,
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
        Ok(self.db.execute(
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
        )? == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Vault;
    use tempfile::tempdir;

    type Test = Result<(), Box<dyn std::error::Error>>;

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
                cloud: true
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
