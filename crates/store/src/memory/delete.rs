use super::{Conversation, Deletion, Proof, Result, Store, StoreError, entry};
use crate::{check_dir, check_file, cipher, exclusive, search};
use rusqlite::{Params, types::FromSql};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

const VERSIONS: &str = "WITH RECURSIVE version(id) AS (
    SELECT id FROM memory WHERE id=?1
    UNION SELECT m.id FROM memory m JOIN version v ON m.replaces=v.id
    UNION SELECT m.replaces FROM memory m JOIN version v ON m.id=v.id WHERE m.replaces IS NOT NULL
) SELECT id FROM version";

/// Whether a longer text repeats an entry. One word is too common to search
/// for, so it has to be the whole text.
fn repeats(text: &str, entries: &[String]) -> bool {
    let text = search::phrase(text);
    entries.iter().any(|entry| {
        text == *entry || entry.split_whitespace().count() > 1 && text.contains(entry.as_str())
    })
}

impl Store {
    fn column<T: FromSql>(&self, sql: &str, params: impl Params) -> Result<Vec<T>> {
        Ok(self
            .db
            .prepare_cached(sql)?
            .query_map(params, |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Everything that holds the text of an entry. Being used in the same
    /// session does not make other entries or evidence part of it.
    pub fn deletion(&self, id: i64) -> Result<Deletion> {
        let all = self.entries()?;
        let mut entries = BTreeSet::new();
        let mut texts = vec![];
        let mut open = vec![id];
        // Deletion covers both originals of a merge, including when this
        // build cannot create new proposals.
        let merged = self
            .db
            .prepare(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='consolidation_parent'",
            )?
            .exists([])?;
        while let Some(next) = open.pop() {
            for version in self.column::<i64>(VERSIONS, [next])? {
                if entries.insert(version) {
                    if merged {
                        open.extend(self.column::<i64>(
                            "SELECT original FROM consolidation_parent WHERE entry=?1
                             UNION SELECT entry FROM consolidation_parent WHERE original=?1",
                            [version],
                        )?);
                    }
                    let entry = entry(&self.db, version)?;
                    let text = search::phrase(&entry.draft.text);
                    open.extend(
                        all.iter()
                            .filter(|e| search::phrase(&e.draft.text) == text)
                            .map(|e| e.id),
                    );
                    texts.push(text);
                    // Short details such as "in tests" appear in any text.
                    let details = [
                        entry.details.exceptions,
                        match entry.details.check {
                            Some(Proof::Question(text)) => Some(text),
                            _ => None,
                        },
                    ];
                    texts.extend(
                        details
                            .into_iter()
                            .flatten()
                            .map(|text| search::phrase(&text))
                            .filter(|text| text.split_whitespace().count() > 3),
                    );
                }
            }
        }
        if entries.is_empty() {
            return Err(StoreError::Missing);
        }

        let mut evidence = BTreeSet::new();
        let mut sessions = BTreeMap::new();
        let mut include = |ids: Vec<String>, reason| {
            for id in ids {
                sessions.entry(id).or_insert(reason);
            }
        };
        for entry in &entries {
            include(
                self.column(
                    "SELECT DISTINCT session FROM memory_use WHERE entry=?1",
                    [entry],
                )?,
                "It loaded the entry",
            );
            include(
                self.column(
                    "SELECT origin FROM memory WHERE id=?1 AND origin IS NOT NULL",
                    [entry],
                )?,
                "The agent wrote the entry in it",
            );
            include(
                self.column(
                    "SELECT reminded FROM memory WHERE id=?1 AND reminded IS NOT NULL",
                    [entry],
                )?,
                "It showed the to-do",
            );
            evidence.extend(self.column::<i64>(
                "SELECT evidence_id FROM evidence_link WHERE memory_id=?1",
                [entry],
            )?);
        }
        let mut statement = self.db.prepare("SELECT id,body,file FROM evidence")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let text = match row.get::<_, Option<String>>(1)? {
                Some(body) => body,
                // A damaged file must not block the deletion of an entry.
                None => self
                    .evidence_file(&row.get::<_, String>(2)?)
                    .unwrap_or_default(),
            };
            if repeats(&text, &texts) {
                evidence.insert(row.get(0)?);
            }
        }
        for proof in &evidence {
            include(
                self.column("SELECT session FROM evidence WHERE id=?1", [proof])?,
                "It contains evidence that is deleted",
            );
        }
        // A title that belongs only to deleted entries is part of them.
        for entry in all.iter().filter(|e| entries.contains(&e.id)) {
            let topic = &entry.draft.topic;
            if all
                .iter()
                .all(|e| entries.contains(&e.id) || e.draft.topic != *topic)
            {
                include(
                    self.column(
                        "SELECT session FROM memory_directory WHERE entry=?1",
                        [entry.id],
                    )?,
                    "It lists the topic of the entry",
                );
            }
        }
        let mut open = sessions.keys().cloned().collect::<Vec<_>>();
        while let Some(id) = open.pop() {
            for copy in
                self.column::<String>("SELECT id FROM session WHERE forked_from=?1", [id])?
            {
                if !sessions.contains_key(&copy) {
                    sessions.insert(copy.clone(), "It is a copy of another one");
                    open.push(copy);
                }
            }
        }

        let affected = |origin: Option<String>| origin.is_some_and(|s| sessions.contains_key(&s));
        let mut notes = vec![];
        let mut unlinked = vec![];
        for other in all.iter().filter(|e| !entries.contains(&e.id)) {
            let origin = self.column("SELECT origin FROM memory WHERE id=?1", [other.id])?;
            if other.status == "candidate" && origin.into_iter().any(affected) {
                notes.push(other.id);
            }
            if other.evidence.iter().any(|proof| evidence.contains(proof)) {
                unlinked.push(other.id);
            }
        }
        let erased = self.column::<String>("SELECT id FROM session WHERE erased=1", [])?;
        Ok(Deletion {
            target: id,
            entries: entries.into_iter().collect(),
            evidence: evidence.into_iter().collect(),
            sessions: sessions
                .into_iter()
                .filter(|(id, _)| !erased.contains(id))
                .map(|(id, reason)| Conversation { id, reason })
                .collect(),
            unlinked,
            notes,
            outside_control: vec![
                "Copies already sent to providers or other agents".into(),
                "User exports, backups, other projects and committed files".into(),
            ],
        })
    }

    /// The caller must present this whole plan for approval. Refuse to extend
    /// the scope silently if a session has used the entry in the meantime.
    /// Delete the listed notes only if the user agreed to that as well.
    pub fn forget(&self, plan: &Deletion, notes: bool) -> Result<Deletion> {
        let tx = self.db.unchecked_transaction()?;
        if self.deletion(plan.target)? != *plan {
            return Err(StoreError::InvalidMemory);
        }
        let mut done = plan.clone();
        if notes {
            done.entries.append(&mut done.notes);
            done.unlinked.retain(|id| !done.entries.contains(id));
        }
        let dir = self.root.join("sessions");
        check_dir(&dir)?;
        let mut locks = vec![];
        for Conversation { id: session, .. } in &done.sessions {
            if !cipher::valid_id(session) {
                return Err(StoreError::Corrupt);
            }
            locks.push(exclusive(&self.root.join(format!("{session}.controller")))?);
            locks.push(exclusive(&dir.join(format!("{session}.lock")))?);
            for suffix in ["log", "watch", "pending"] {
                check_file(&dir.join(format!("{session}.{suffix}")))?;
            }
        }
        for id in &done.entries {
            tx.execute("DELETE FROM memory_search WHERE rowid=?1", [id])?;
            tx.execute("DELETE FROM evidence_link WHERE memory_id=?1", [id])?;
            tx.execute("DELETE FROM memory WHERE id=?1", [id])?;
        }
        for id in &done.evidence {
            tx.execute("DELETE FROM evidence_link WHERE evidence_id=?1", [id])?;
            tx.execute("DELETE FROM evidence_search WHERE rowid=?1", [id])?;
            tx.execute("DELETE FROM evidence WHERE id=?1", [id])?;
        }
        self.seal_withdrawals()?;
        for Conversation { id: session, .. } in &done.sessions {
            tx.execute("INSERT INTO journal_removal VALUES(?1)", [session])?;
            tx.execute("DELETE FROM task WHERE session_id=?1", [session])?;
            tx.execute("DELETE FROM agent_file WHERE session=?1", [session])?;
            // Remaining evidence and notes still name their session.
            tx.execute(
                "DELETE FROM session WHERE id=?1
                AND NOT EXISTS (SELECT 1 FROM evidence WHERE session=?1)
                AND NOT EXISTS (SELECT 1 FROM memory WHERE origin=?1)",
                [session],
            )?;
            tx.execute("UPDATE session SET erased=1 WHERE id=?1", [session])?;
        }
        tx.commit()?;
        self.cleanup_evidence_files()?;
        self.cleanup_erased_journals()?;
        self.truncate_log()?;
        drop(locks);
        Ok(done)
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
                    .prepare_cached("SELECT 1 FROM session WHERE id=?1 AND erased=0")?
                    .exists([&id])?
            {
                return Err(StoreError::Corrupt);
            }
            for suffix in ["watch", "log", "pending"] {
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
