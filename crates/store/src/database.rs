//! Recovery keeps conversation data in the encrypted journal. The separate
//! evidence tables hold only redacted excerpts after explicit project consent.

use std::path::Path;

use ievolve_core::RetrySafety;
use rusqlite::{Connection, Result};

pub struct Catalog<'a>(&'a Connection);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Intent,
    Done,
    Failed,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub seq: u32,
    pub tool: String,
    pub retry: RetrySafety,
    pub state: StepState,
}

const MIGRATIONS: &[&str] = &[
    include_str!("database/001.sql"),
    include_str!("database/002.sql"),
    include_str!("database/003.sql"),
    include_str!("database/004.sql"),
    include_str!("database/005.sql"),
    include_str!("database/006.sql"),
    include_str!("database/007.sql"),
    include_str!("database/008.sql"),
    include_str!("database/009.sql"),
    include_str!("database/010.sql"),
    include_str!("database/011.sql"),
    include_str!("database/012.sql"),
    include_str!("database/013.sql"),
    include_str!("database/014.sql"),
    include_str!("database/015.sql"),
    include_str!("database/016.sql"),
    include_str!("database/017.sql"),
    include_str!("database/018.sql"),
    include_str!("database/019.sql"),
    include_str!("database/020.sql"),
    include_str!("database/021.sql"),
];

/// Read one consistent catalog without creating or upgrading it.
pub(crate) fn read_only(path: &Path) -> Result<Connection> {
    use rusqlite::OpenFlags;
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    read_snapshot(db)
}

pub(crate) fn read_snapshot(db: Connection) -> Result<Connection> {
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY; BEGIN;")?;
    let version: u32 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version as usize != MIGRATIONS.len() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(db)
}

pub(crate) fn open(path: &Path) -> Result<Connection> {
    writable(path, true)
}

#[cfg(feature = "learning")]
pub(crate) fn existing(path: &Path) -> Result<Connection> {
    writable(path, false)
}

fn writable(path: &Path, create: bool) -> Result<Connection> {
    use rusqlite::{OpenFlags, TransactionBehavior};
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    if create {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let mut db = Connection::open_with_flags(path, flags)?;
    db.execute_batch(
        "
        PRAGMA trusted_schema = OFF;
        PRAGMA foreign_keys = ON;
        PRAGMA secure_delete = ON;
        PRAGMA synchronous = FULL;
    ",
    )?;
    // Keep the version read, schema changes and version write under the same lock.
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: u32 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if !create && version == 0 {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let pending = MIGRATIONS.get(version as usize..).ok_or_else(|| {
        rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_SCHEMA),
            Some("database schema is newer than this version of iEvolve".into()),
        )
    })?;
    if !pending.is_empty() {
        for sql in pending {
            tx.execute_batch(sql)?;
        }
        if version < 14 {
            // These optional tables may exist even when learning is disabled.
            // Record earlier assignments before normal evidence expiry runs.
            if tx.table_exists(None, "queue_job")? {
                tx.execute(
                    "UPDATE session SET evaluation_split='practice' WHERE id IN
                     (SELECT run FROM queue_job WHERE kind='review')",
                    [],
                )?;
            }
            if tx.table_exists(None, "consolidation_input")? {
                tx.execute(
                    "UPDATE session SET evaluation_split='practice' WHERE id IN
                     (SELECT session FROM evidence e JOIN consolidation_input i ON i.evidence=e.id)",
                    [],
                )?;
            }
        }
        if version < 19 && tx.table_exists(None, "retrospective_review")? {
            // Before source withdrawals had a durable marker, deleting any
            // source removed the whole review. Preserve a newer selection.
            tx.execute(
                "INSERT INTO pack_withdrawal(pack_id,version,selected,selected_claim)
                 SELECT v.pack_id,v.version,other.version,other.effect_claim
                 FROM pack_version v JOIN pack p ON p.id=v.pack_id
                 LEFT JOIN pack_version other ON other.pack_id=p.id
                     AND other.version=p.active_version AND other.version<>v.version
                 WHERE v.source='review' AND v.state IN ('active','canary','retired')
                 AND NOT EXISTS (SELECT 1 FROM retrospective_review r WHERE r.id=v.review_id)",
                [],
            )?;
        }
        tx.pragma_update(None, "user_version", MIGRATIONS.len() as i64)?;
    }
    tx.commit()?;
    db.execute_batch("PRAGMA journal_mode=WAL;")?;
    Ok(db)
}

impl crate::Store {
    pub fn catalog(&self) -> Catalog<'_> {
        Catalog(&self.db)
    }
}

impl Catalog<'_> {
    fn ids(&self, sql: &str, params: impl rusqlite::Params) -> Result<Vec<String>> {
        self.0
            .prepare(sql)?
            .query_map(params, |row| row.get(0))?
            .collect()
    }

    pub fn session_ids(&self) -> Result<Vec<String>> {
        self.ids(
            "SELECT id FROM session WHERE erased=0 ORDER BY created_at,id",
            [],
        )
    }

    pub fn create_task(&self, session: &str, id: &str) -> Result<()> {
        self.0.execute(
            "INSERT INTO task(session_id,id) VALUES (?1,?2)",
            [session, id],
        )?;
        Ok(())
    }

    pub fn task_ids(&self, session: &str) -> Result<Vec<String>> {
        self.ids(
            "SELECT id FROM task WHERE session_id=?1 ORDER BY created_at,id",
            [session],
        )
    }

    pub fn create_run(&self, task: &str, id: &str) -> Result<()> {
        self.0
            .execute("INSERT INTO run(task_id,id) VALUES (?1,?2)", [task, id])?;
        Ok(())
    }

    pub fn run_ids(&self, task: &str) -> Result<Vec<String>> {
        self.ids(
            "SELECT id FROM run WHERE task_id=?1 ORDER BY started_at,id",
            [task],
        )
    }

    pub fn start_step(&self, run: &str, seq: u32, tool: &str, retry: RetrySafety) -> Result<()> {
        let retry = match retry {
            RetrySafety::Repeatable => "repeatable",
            RetrySafety::CheckFirst => "check_first",
        };
        self.0.execute(
            "INSERT INTO step(run_id,seq,tool,retry) VALUES (?1,?2,?3,?4)",
            (run, seq, tool, retry),
        )?;
        Ok(())
    }

    pub fn finish_step(&self, run: &str, seq: u32, ok: bool) -> Result<()> {
        let state = if ok { "done" } else { "failed" };
        let changed = self.0.execute(
            "UPDATE step SET state=?3 WHERE run_id=?1 AND seq=?2 AND state='intent'",
            (run, seq, state),
        )?;
        if changed == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }

    pub fn steps(&self, run: &str) -> Result<Vec<Step>> {
        self.0
            .prepare("SELECT seq,tool,retry,state FROM step WHERE run_id=?1 ORDER BY seq")?
            .query_map([run], |row| {
                Ok(Step {
                    seq: row.get(0)?,
                    tool: row.get(1)?,
                    retry: match row.get::<_, String>(2)?.as_str() {
                        "check_first" => RetrySafety::CheckFirst,
                        "repeatable" => RetrySafety::Repeatable,
                        _ => return Err(rusqlite::Error::InvalidQuery),
                    },
                    state: match row.get::<_, String>(3)?.as_str() {
                        "intent" => StepState::Intent,
                        "done" => StepState::Done,
                        "failed" => StepState::Failed,
                        "unknown" => StepState::Unknown,
                        _ => return Err(rusqlite::Error::InvalidQuery),
                    },
                })
            })?
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

    fn old_db(path: &Path) -> Result<Connection> {
        let db = Connection::open(path)?;
        db.execute_batch(include_str!("database/001.sql"))?;
        db.execute_batch("
            INSERT INTO session(id) VALUES ('s1');
            INSERT INTO session(id,forked_from) VALUES ('s2','s1');
            INSERT INTO task(id,session_id) VALUES ('t1','s1');
            INSERT INTO run(id,task_id) VALUES ('r1','t1');
            INSERT INTO step(run_id,seq,tool,state) VALUES ('r1',7,'edit','intent'),('r1',2,'read','done');
            PRAGMA user_version=1;
        ")?;
        Ok(db)
    }

    #[test]
    fn upgrade_keeps_prior_rows_and_defaults_unknown_retry_safety_to_check_first() -> TestResult {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("state.db");
        drop(old_db(&path)?);
        for _ in 0..2 {
            let db = open(&path)?;
            let catalog = Catalog(&db);
            assert_eq!(catalog.session_ids()?, ["s1", "s2"]);
            assert_eq!(catalog.task_ids("s1")?, ["t1"]);
            assert!(catalog.task_ids("s2")?.is_empty());
            assert_eq!(catalog.run_ids("t1")?, ["r1"]);
            assert_eq!(
                catalog.steps("r1")?,
                [
                    Step {
                        seq: 2,
                        tool: "read".into(),
                        retry: RetrySafety::CheckFirst,
                        state: StepState::Done
                    },
                    Step {
                        seq: 7,
                        tool: "edit".into(),
                        retry: RetrySafety::CheckFirst,
                        state: StepState::Intent
                    },
                ]
            );
            let version: i64 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
            assert_eq!(version, MIGRATIONS.len() as i64);
        }
        Ok(())
    }

    #[test]
    fn evidence_keeps_its_links_and_numbers_when_a_kind_is_added() -> TestResult {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("state.db");
        let old = Connection::open(&path)?;
        for sql in &MIGRATIONS[..9] {
            old.execute_batch(sql)?;
        }
        old.execute_batch(
            "
            INSERT INTO session(id) VALUES ('s1');
            INSERT INTO evidence_consent VALUES(1,1);
            INSERT INTO evidence(id,session,sequence,collected_at,kind,source,body) VALUES
                (3,'s1',1,50,'correction','user','use cents'),(9,'s1',2,60,'check','verifier','ok');
            INSERT INTO evidence_link VALUES(4,3);
            DELETE FROM evidence WHERE id=9;
            PRAGMA user_version=9;
        ",
        )?;
        drop(old);
        let db = open(&path)?;
        let row = db.query_row(
            "SELECT id,collected_at,important,body FROM evidence JOIN evidence_link ON evidence_id=id",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        assert_eq!(row, (3, 50, true, "use cents".to_owned()));
        // The restriction of the link still applies to the new table.
        assert!(db.execute("DELETE FROM evidence WHERE id=3", []).is_err());
        let insert =
            "INSERT INTO evidence(session,sequence,kind,source,body) VALUES('s1',3,?1,?2,'x')";
        // The earlier permission covers the old kinds only.
        assert!(db.execute(insert, ["edit", "project"]).is_err());
        db.execute(insert, ["goal", "user"])?;
        assert_eq!(db.last_insert_rowid(), 10);
        db.execute("UPDATE evidence_consent SET edits=1", [])?;
        db.execute(insert, ["edit", "project"])?;
        for source in ["user", "verifier", "outside"] {
            assert!(db.execute(insert, ["edit", source]).is_err());
        }
        let broken = db.prepare("PRAGMA foreign_key_check")?.exists([])?;
        assert!(!broken);
        Ok(())
    }

    #[test]
    fn evaluation_upgrade_keeps_prior_packs_and_starts_with_no_assignments() -> TestResult {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("state.db");
        let old = Connection::open(&path)?;
        for sql in &MIGRATIONS[..12] {
            old.execute_batch(sql)?;
        }
        old.execute_batch(
            "INSERT INTO blob VALUES(printf('%064d',1));
             INSERT INTO pack(id,title) VALUES('p','Original');
             INSERT INTO pack_version(pack_id,version,title,content_sha,source)
                VALUES('p',1,'Original',printf('%064d',1),'user');
             PRAGMA user_version=12;",
        )?;
        drop(old);
        for _ in 0..2 {
            let db = open(&path)?;
            assert!(db.prepare(
                "SELECT 1 FROM pack_version WHERE pack_id='p' AND state='draft' AND effect_claim='unproven'",
            )?.exists([])?);
            assert!(!db.prepare("SELECT 1 FROM evaluation")?.exists([])?);
            assert!(!db.prepare("SELECT 1 FROM evaluation_split")?.exists([])?);
            assert!(!db.prepare("PRAGMA foreign_key_check")?.exists([])?);
        }
        Ok(())
    }

    #[test]
    fn holdout_upgrade_keeps_previous_assignments_before_evidence_expiry() -> TestResult {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("state.db");
        let old = Connection::open(&path)?;
        for sql in &MIGRATIONS[..13] {
            old.execute_batch(sql)?;
        }
        old.execute_batch(
            "INSERT INTO session(id) VALUES ('unused'),('reviewed'),('assigned'),('linked');
             INSERT INTO evidence_consent VALUES(1,1,1);
             INSERT INTO evidence(id,session,sequence,kind,source,body)
                VALUES(1,'assigned',1,'goal','user','first'),(2,'linked',1,'goal','user','second');
             INSERT INTO evidence_link VALUES(1,2);
             CREATE TABLE queue_job(run TEXT,kind TEXT);
             INSERT INTO queue_job VALUES('reviewed','review');
             CREATE TABLE consolidation_input(evidence INTEGER);
             INSERT INTO consolidation_input VALUES(1);
             PRAGMA user_version=13;",
        )?;
        drop(old);
        let db = open(&path)?;
        db.execute("DELETE FROM evidence WHERE id=1", [])?;
        for id in ["reviewed", "assigned", "linked"] {
            assert!(
                db.execute(
                    "UPDATE session SET evaluation_split='holdout' WHERE id=?1",
                    [id]
                )
                .is_err()
            );
        }
        db.execute(
            "UPDATE session SET evaluation_split='holdout' WHERE id='unused'",
            [],
        )?;
        Ok(())
    }

    #[test]
    fn schedule_upgrade_binds_existing_holdouts_without_charging_them() -> TestResult {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("state.db");
        let old = Connection::open(&path)?;
        for sql in &MIGRATIONS[..14] {
            old.execute_batch(sql)?;
        }
        old.execute_batch(
            "INSERT INTO evaluation_split(digest,split) VALUES
                (printf('%064d',1),'holdout'),(printf('%064d',2),'holdout'),
                (printf('%064d',3),'practice');
             INSERT INTO evaluation(split,class,source_sha,change_sha,sealed) VALUES
                ('holdout','positive',printf('%064d',1),printf('%064d',2),X'01'),
                ('practice','negative',printf('%064d',3),printf('%064d',3),X'02');
             PRAGMA user_version=14;",
        )?;
        drop(old);
        for _ in 0..2 {
            let db = writable(&path, false)?;
            let members = db.query_row(
                "SELECT count(*),count(DISTINCT family) FROM evaluation_family",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )?;
            assert_eq!(members, (2, 1));
            assert!(!db.prepare("SELECT 1 FROM evaluation_usage")?.exists([])?);
            assert!(!db.prepare("PRAGMA foreign_key_check")?.exists([])?);
        }
        Ok(())
    }

    #[test]
    fn pack_versions_keep_their_content_parent_and_source() -> TestResult {
        let dir = tempfile::tempdir()?;
        let db = open(&dir.path().join("state.db"))?;
        db.execute_batch(
            "INSERT INTO blob VALUES(printf('%064d',1)),(printf('%064d',2));
             INSERT INTO pack(id,title) VALUES('a','First'),('b','Second');
             INSERT INTO pack_version(pack_id,version,title,content_sha,source)
                VALUES('a',1,'Original',printf('%064d',1),'user');
             INSERT INTO pack_version(pack_id,version,title,content_sha,parent_version,source,offer_id,review_id)
                VALUES('a',2,'First',printf('%064d',2),1,'review',7,11);",
        )?;
        let insert = "INSERT INTO pack_version
            (title,pack_id,version,content_sha,parent_version,source,offer_id,review_id)";
        for values in [
            "'a',0,printf('%064d',1),NULL,'user',NULL,NULL",
            "'a',4294967296,printf('%064d',1),NULL,'user',NULL,NULL",
            "'a',3,printf('%064d',3),2,'user',NULL,NULL",
            "'a',3,printf('%064d',1),3,'user',NULL,NULL",
            "'b',3,printf('%064d',1),2,'user',NULL,NULL",
            "'a',3,printf('%064d',1),2,'review',NULL,11",
            "'a',3,printf('%064d',1),2,'review',7,NULL",
            "'a',3,printf('%064d',1),2,'user',7,11",
            "'a',3,printf('%064d',1),2,'other',NULL,NULL",
        ] {
            let sql = format!("{insert} VALUES('Title',{values})");
            assert!(db.prepare(&sql)?.execute([]).is_err(), "{values}");
        }
        for change in [
            "version=3",
            "title='Changed'",
            "content_sha=printf('%064d',1)",
            "parent_version=NULL",
            "source='user',offer_id=NULL,review_id=NULL",
            "review_id=12",
            "offer_id=8",
            "created_at=2",
            "state='approved'",
            "effect_claim='proven'",
        ] {
            let sql = format!("UPDATE pack_version SET {change} WHERE version=2");
            assert!(db.prepare(&sql)?.execute([]).is_err(), "{change}");
        }
        assert!(
            db.execute(
                "INSERT OR REPLACE INTO pack_version(pack_id,version,title,content_sha,source)
                 VALUES('a',2,'Changed',printf('%064d',1),'user')",
                [],
            )
            .is_err()
        );
        db.execute(
            "UPDATE pack_version SET state='practiced' WHERE version=2",
            [],
        )?;
        Ok(())
    }

    #[test]
    fn active_version_and_approval_refer_to_the_exact_pack_version() -> TestResult {
        let dir = tempfile::tempdir()?;
        let mut db = open(&dir.path().join("state.db"))?;
        let tx = db.transaction()?;
        tx.execute_batch(
            "INSERT INTO blob VALUES(printf('%064d',1)),(printf('%064d',2));
             INSERT INTO pack(id,title,active_version) VALUES('a','First',4294967295),('b','Second',NULL);
             INSERT INTO pack_version(pack_id,version,title,content_sha,source)
                VALUES('a',4294967295,'First',printf('%064d',1),'user');",
        )?;
        tx.commit()?;
        assert!(
            db.execute("UPDATE pack SET active_version=4294967295 WHERE id='b'", [])
                .is_err()
        );
        let decide =
            "INSERT INTO approval(id,pack_id,version,content_sha,scope,decision,decided_by)
            VALUES(?1,'a',4294967295,printf('%064d',?2),'project',?3,?4)";
        for decision in ["approve", "reject", "rollback"] {
            assert!(db.execute(decide, ("rule", 1, decision, "rule")).is_err());
        }
        assert!(db.execute(decide, ("user", 2, "approve", "user")).is_err());
        db.execute(decide, ("user", 1, "approve", "user"))?;
        db.execute(decide, ("rule", 1, "suspend", "rule"))?;
        db.execute("DELETE FROM pack WHERE id='a'", [])?;
        assert!(!db.prepare("SELECT 1 FROM approval")?.exists([])?);
        assert!(!db.prepare("PRAGMA foreign_key_check")?.exists([])?);
        Ok(())
    }

    #[test]
    fn migration_failure_rolls_back_and_future_versions_are_rejected() -> TestResult {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("state.db");
        let old = old_db(&path)?;
        old.execute_batch("CREATE TABLE store_key(unexpected INTEGER);")?;
        drop(old);
        assert!(open(&path).is_err());
        let db = Connection::open(&path)?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        assert_eq!(version, 1);
        assert!(db.prepare("SELECT retry FROM step").is_err());
        assert!(db.prepare("SELECT hash FROM blob").is_err());
        db.execute_batch("PRAGMA user_version=999;")?;
        drop(db);
        assert!(open(&path).is_err());
        let db = Connection::open(path)?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        assert_eq!(version, 999);
        let count: i64 = db.query_row("SELECT count(*) FROM step", [], |row| row.get(0))?;
        assert_eq!(count, 2);
        Ok(())
    }

    #[test]
    fn writes_are_related_and_an_intent_can_only_finish_once() -> TestResult {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("state.db");
        let db = open(&path)?;
        let catalog = Catalog(&db);
        db.execute("INSERT INTO session(id) VALUES ('s1')", [])?;
        assert!(catalog.create_task("absent", "t").is_err());
        catalog.create_task("s1", "t")?;
        assert!(catalog.create_run("absent", "r").is_err());
        catalog.create_run("t", "r")?;
        assert!(
            catalog
                .start_step("absent", 0, "edit", RetrySafety::CheckFirst)
                .is_err()
        );
        catalog.start_step("r", 0, "read", RetrySafety::Repeatable)?;
        assert!(
            catalog
                .start_step("r", 0, "read", RetrySafety::Repeatable)
                .is_err()
        );
        assert_eq!(catalog.steps("r")?[0].state, StepState::Intent);
        catalog.finish_step("r", 0, false)?;
        assert!(catalog.finish_step("r", 0, true).is_err());
        let reopened = open(&path)?;
        assert_eq!(
            Catalog(&reopened).steps("r")?,
            [Step {
                seq: 0,
                tool: "read".into(),
                retry: RetrySafety::Repeatable,
                state: StepState::Failed
            }]
        );
        assert!(Catalog(&reopened).create_task("absent", "t2").is_err());
        Ok(())
    }

    #[test]
    fn constraints_protect_metadata_and_preserve_forks_and_tasks() -> TestResult {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("state.db");
        drop(old_db(&path)?);
        let db = open(&path)?;
        for sql in [
            "INSERT INTO session(id) VALUES ('../s')",
            "INSERT INTO task(id,session_id) VALUES ('a private goal','s1')",
            "INSERT INTO step(run_id,seq,tool) VALUES ('r1',9,'read file')",
            "INSERT INTO step(run_id,seq,tool) VALUES ('r1',-1,'read')",
            "UPDATE step SET state='bogus'",
            "UPDATE step SET retry='unsafe'",
            "INSERT INTO blob(hash) VALUES ('not-a-hash')",
            "INSERT INTO store_key(singleton,id) VALUES (2,'0123456789abcdef0123456789abcdef')",
            "INSERT INTO store_key(singleton,id) VALUES (1,'key payload')",
        ] {
            assert!(db.execute(sql, []).is_err(), "{sql}");
        }
        db.execute("DELETE FROM session WHERE id='s1'", [])?;
        assert_eq!(Catalog(&db).session_ids()?, ["s2"]);
        for sql in [
            "SELECT session_id FROM task WHERE id='t1'",
            "SELECT forked_from FROM session WHERE id='s2'",
        ] {
            let parent: Option<String> = db.query_row(sql, [], |row| row.get(0))?;
            assert_eq!(parent, None);
        }
        Ok(())
    }
}
