//! Remember files that the agent changed, to notice later edits. Nothing is
//! stored unless the project allows evidence that covers such edits.
use crate::{Store, StoreError};
use rusqlite::{Connection, params};

type Result<T> = std::result::Result<T, StoreError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentFile {
    pub path: String,
    /// The last session that changed the file, and its event at that time.
    pub session: String,
    pub sequence: u64,
    /// Compare the file with its content in this project snapshot.
    pub snapshot: String,
}

fn watching(db: &Connection) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT 1 FROM evidence_consent WHERE enabled=1 AND edits=1")?
        .exists([])?)
}

impl Store {
    /// Whether later edits to files of the agent may be saved.
    pub fn watching_edits(&self) -> Result<bool> {
        watching(&self.db)
    }

    /// Claim the question for projects that allowed evidence before it covered
    /// later edits. Like the first question, it is asked once.
    pub fn claim_edit_prompt(&self) -> Result<bool> {
        Ok(self.db.execute(
            "UPDATE evidence_consent SET edits=0 WHERE enabled=1 AND edits IS NULL",
            [],
        )? == 1)
    }

    pub fn allow_edits(&self) -> Result<()> {
        self.db
            .execute("UPDATE evidence_consent SET edits=1 WHERE enabled=1", [])?;
        Ok(())
    }

    /// Call before the agent writes. If the write is interrupted, its result
    /// is never taken for an edit by someone else.
    pub fn hold_agent_files(&self, paths: &[String]) -> Result<()> {
        self.each(paths, "UPDATE agent_file SET snapshot=NULL WHERE path=?1")
    }

    /// The agent changed these files in a message of a session.
    pub fn save_agent_files(
        &self,
        session: &str,
        message: usize,
        sequence: u64,
        snapshot: &str,
        paths: &[String],
    ) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        if !watching(&tx)? || self.is_holdout_session(session)? {
            return Ok(());
        }
        let message = i64::try_from(message).map_err(|_| StoreError::Corrupt)?;
        let sequence = i64::try_from(sequence).map_err(|_| StoreError::Corrupt)?;
        for path in paths {
            // Keep the first message, because undo can go back to a later one.
            tx.execute(
                "INSERT INTO agent_file(path,session,message,sequence) VALUES(?1,?2,?3,?4)
                ON CONFLICT(path,session) DO UPDATE SET
                    sequence=excluded.sequence, changed=excluded.changed,
                    message=min(message,excluded.message)",
                params![path, session, message, sequence],
            )?;
            tx.execute(
                "UPDATE agent_file SET snapshot=?2 WHERE path=?1",
                [path.as_str(), snapshot],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Files to compare, each with the session that changed it last.
    pub fn agent_files(&self) -> Result<Vec<AgentFile>> {
        // Writers of the same path share a snapshot. Exclude the last writer
        // after ranking, or the same bytes could appear under an older session.
        // On tied timestamps prefer exclusion, as sequences are session-local.
        let mut statement = self.db.prepare(
            "WITH writers AS (
                SELECT path,session,sequence,snapshot,evaluation_split,
                    row_number() OVER (PARTITION BY path ORDER BY changed DESC,
                        evaluation_split IS 'holdout' DESC,sequence DESC) AS position
                FROM agent_file JOIN session ON session.id=agent_file.session
                WHERE snapshot IS NOT NULL
             )
             SELECT path,session,sequence,snapshot FROM writers
             WHERE position=1 AND evaluation_split IS NOT 'holdout' ORDER BY path",
        )?;
        let files = statement
            .query_map([], |r| {
                Ok(AgentFile {
                    path: r.get(0)?,
                    session: r.get(1)?,
                    sequence: r.get::<_, i64>(2)?.unsigned_abs(),
                    snapshot: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(files)
    }

    /// Compare these files with a newer snapshot from now on.
    pub fn renew_agent_files(&self, paths: &[String], snapshot: &str) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        for path in paths {
            tx.execute(
                "UPDATE agent_file SET snapshot=?2 WHERE path=?1",
                [path.as_str(), snapshot],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The user went back to before a message. Files that the session changed
    /// earlier are still files of the agent.
    pub fn rewind_agent_files(
        &self,
        session: &str,
        message: usize,
        paths: &[String],
        snapshot: &str,
    ) -> Result<()> {
        let message = i64::try_from(message).map_err(|_| StoreError::Corrupt)?;
        self.db.execute(
            "DELETE FROM agent_file WHERE session=?1 AND message>=?2",
            params![session, message],
        )?;
        self.renew_agent_files(paths, snapshot)
    }

    pub fn forget_agent_files(&self, paths: &[String]) -> Result<()> {
        self.each(paths, "DELETE FROM agent_file WHERE path=?1")
    }

    fn each(&self, paths: &[String], sql: &str) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        for path in paths {
            tx.execute(sql, [path])?;
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{evidence::Kind, tests::Vault};
    type Test = std::result::Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn files_follow_sessions_undo_and_permission() -> Test {
        let dir = tempfile::tempdir()?;
        let store = Store::open_in(dir.path(), &Vault::default())?;
        let (a, b) = (store.create_session()?, store.create_session()?);
        let id = |c: &str| c.repeat(40);
        let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let known = |store: &Store| -> Result<Vec<(String, String, String)>> {
            Ok(store
                .agent_files()?
                .into_iter()
                .map(|f| (f.path, f.session, f.snapshot))
                .collect())
        };
        store.save_agent_files(&a, 1, 1, &id("0"), &names(&["x"]))?;
        assert!(known(&store)?.is_empty());

        store.set_collection(true)?;
        store.save_agent_files(&a, 1, 5, &id("1"), &names(&["x", "y"]))?;
        store.save_agent_files(&a, 2, 9, &id("2"), &names(&["x", "z"]))?;
        let row = |path: &str, session: &str, snapshot| (path.into(), session.into(), id(snapshot));
        assert_eq!(
            known(&store)?,
            [row("x", &a, "2"), row("y", &a, "1"), row("z", &a, "2")]
        );
        // A write in progress hides the file. The other session is the last one.
        store.hold_agent_files(&names(&["x"]))?;
        assert_eq!(known(&store)?.len(), 2);
        store
            .db
            .execute("UPDATE agent_file SET changed=changed-9", [])?;
        store.save_agent_files(&b, 1, 3, &id("3"), &names(&["x"]))?;
        assert_eq!(known(&store)?[0], row("x", &b, "3"));
        store.rewind_agent_files(&b, 1, &names(&["x"]), &id("2"))?;
        assert_eq!(known(&store)?[0], row("x", &a, "2"));
        // Going back to before message 2 keeps the work of message 1.
        store.rewind_agent_files(&a, 2, &names(&["x", "z"]), &id("1"))?;
        assert_eq!(known(&store)?, [row("x", &a, "1"), row("y", &a, "1")]);
        store.forget_agent_files(&names(&["y"]))?;
        assert_eq!(known(&store)?.len(), 1);

        store.set_collection(false)?;
        assert!(known(&store)?.is_empty());
        assert!(!store.watching_edits()?);
        Ok(())
    }

    #[test]
    fn an_older_permission_does_not_cover_later_edits() -> Test {
        let dir = tempfile::tempdir()?;
        let store = Store::open_in(dir.path(), &Vault::default())?;
        let session = store.create_session()?;
        assert!(!store.claim_edit_prompt()?);
        store.set_collection(true)?;
        assert!(store.watching_edits()? && !store.claim_edit_prompt()?);
        store
            .db
            .execute("UPDATE evidence_consent SET edits=NULL", [])?;
        assert!(store.collecting()? && !store.watching_edits()?);
        let save = |kind| store.collect(&session, 1, kind, "text", &"".into());
        assert_eq!(save(Kind::Edit)?, None);
        assert!(save(Kind::Goal)?.is_some());
        assert!(store.claim_edit_prompt()? && !store.claim_edit_prompt()?);
        assert!(!store.watching_edits()?);
        store.allow_edits()?;
        assert!(store.watching_edits()? && save(Kind::Edit)?.is_some());
        let last = store.evidence(None)?.pop().ok_or("evidence")?;
        assert_eq!((last.source.as_str(), last.important), ("project", true));
        Ok(())
    }
}
