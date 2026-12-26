use super::{Deletion, Result, Store, StoreError};
use crate::{check_dir, check_file, cipher, exclusive};
use std::fs;

// Follow provenance in both directions. Reading a second entry in the same
// session does not make it a derivative of the first one.
const RELATED:&str="WITH RECURSIVE related(kind,id) AS (
    SELECT 'entry',id FROM memory WHERE id=?1
    UNION SELECT 'entry',m.id FROM memory m JOIN related r ON r.kind='entry' AND m.replaces=r.id
    UNION SELECT 'entry',m.replaces FROM memory m JOIN related r ON r.kind='entry' AND m.id=r.id WHERE m.replaces IS NOT NULL
    UNION SELECT 'entry',m.id FROM memory m JOIN related r ON r.kind='session' AND m.origin=r.id
    UNION SELECT 'entry',l.memory_id FROM evidence_link l JOIN related r ON r.kind='proof' AND l.evidence_id=r.id
    UNION SELECT 'proof',l.evidence_id FROM evidence_link l JOIN related r ON r.kind='entry' AND l.memory_id=r.id
    UNION SELECT 'proof',e.id FROM evidence e JOIN related r ON r.kind='session' AND e.session=r.id
    UNION SELECT 'session',e.session FROM evidence e JOIN related r ON r.kind='proof' AND e.id=r.id
    UNION SELECT 'session',m.origin FROM memory m JOIN related r ON r.kind='entry' AND m.id=r.id WHERE m.origin IS NOT NULL
    UNION SELECT 'session',u.session FROM memory_use u JOIN related r ON r.kind='entry' AND u.entry=r.id
    UNION SELECT 'session',d.session FROM memory_directory d JOIN related r ON r.kind='entry' AND d.entry=r.id
    UNION SELECT 'session',s.id FROM session s JOIN related r ON r.kind='session' AND s.forked_from=r.id
) SELECT kind,id FROM related ORDER BY kind,id";

impl Store {
    pub fn deletion(&self, id: i64) -> Result<Deletion> {
        let mut plan = Deletion {
            target: id,
            entries: vec![],
            evidence: vec![],
            sessions: vec![],
            outside_control: vec![
                "Copies already sent to providers or other agents".into(),
                "User exports, backups, other projects and committed files".into(),
            ],
        };
        let mut statement = self.db.prepare(RELATED)?;
        let mut rows = statement.query([id])?;
        while let Some(row) = rows.next()? {
            match row.get::<_, String>(0)?.as_str() {
                "entry" => plan.entries.push(row.get(1)?),
                "proof" => plan.evidence.push(row.get(1)?),
                "session" => plan.sessions.push(row.get(1)?),
                _ => return Err(StoreError::Corrupt),
            }
        }
        if plan.entries.is_empty() {
            return Err(StoreError::Missing);
        }
        Ok(plan)
    }

    /// The caller must present this whole plan for approval. Refuse to extend
    /// the scope silently if a session has used the entry in the meantime.
    pub fn forget(&self, plan: &Deletion) -> Result<Deletion> {
        let tx = self.db.unchecked_transaction()?;
        if self.deletion(plan.target)? != *plan {
            return Err(StoreError::InvalidMemory);
        }
        let dir = self.root.join("sessions");
        check_dir(&dir)?;
        let mut locks = vec![];
        for session in &plan.sessions {
            if !cipher::valid_id(session) {
                return Err(StoreError::Corrupt);
            }
            locks.push(exclusive(&self.root.join(format!("{session}.controller")))?);
            locks.push(exclusive(&dir.join(format!("{session}.lock")))?);
            for suffix in ["log", "watch"] {
                check_file(&dir.join(format!("{session}.{suffix}")))?;
            }
        }
        for id in &plan.entries {
            tx.execute("DELETE FROM memory_search WHERE rowid=?1", [id])?;
            tx.execute("DELETE FROM evidence_link WHERE memory_id=?1", [id])?;
            tx.execute("DELETE FROM memory WHERE id=?1", [id])?;
        }
        for id in &plan.evidence {
            tx.execute("DELETE FROM evidence_search WHERE rowid=?1", [id])?;
            tx.execute("DELETE FROM evidence WHERE id=?1", [id])?;
        }
        for session in &plan.sessions {
            tx.execute("INSERT INTO journal_removal VALUES(?1)", [session])?;
            tx.execute("DELETE FROM task WHERE session_id=?1", [session])?;
            tx.execute("DELETE FROM session WHERE id=?1", [session])?;
        }
        tx.commit()?;
        self.cleanup_evidence_files()?;
        self.cleanup_erased_journals()?;
        self.truncate_log()?;
        drop(locks);
        Ok(plan.clone())
    }

    fn truncate_log(&self) -> Result<()> {
        if self
            .db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                r.get::<_, i32>(0)
            })?
            != 0
        {
            return Err(StoreError::Busy);
        }
        Ok(())
    }

    pub(crate) fn cleanup_erased_journals(&self) -> Result<()> {
        let ids = self
            .db
            .prepare("SELECT session FROM journal_removal")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if ids.is_empty() {
            return Ok(());
        }
        let dir = self.root.join("sessions");
        check_dir(&dir)?;
        for id in ids {
            if !cipher::valid_id(&id)
                || self
                    .db
                    .prepare_cached("SELECT 1 FROM session WHERE id=?1")?
                    .exists([&id])?
            {
                return Err(StoreError::Corrupt);
            }
            for suffix in ["watch", "log"] {
                let path = dir.join(format!("{id}.{suffix}"));
                check_file(&path)?;
                match fs::remove_file(path) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                    _ => {}
                }
            }
        }
        self.truncate_log()?;
        self.db.execute("DELETE FROM journal_removal", [])?;
        Ok(())
    }
}
