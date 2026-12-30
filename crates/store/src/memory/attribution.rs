//! Local per-run memory provenance. No prompts, responses, commands or memory
//! text are copied to the attribution table.
use super::{Audience, Entry, Result, Store, StoreError};
use crate::blob;
use ievolve_core::{CheckResult, Verdict};
use rusqlite::params;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionReason {
    Task,
    Pinned,
    Project,
    Due,
    Cue,
    Reload,
    Correction,
    Search,
    Read,
    History,
}

impl SelectionReason {
    pub fn initial(entry: &Entry) -> Self {
        if matches!(entry.details.when, Some(super::When::Date(_))) {
            Self::Due
        } else if entry.pinned {
            Self::Pinned
        } else if project_scope(&entry.draft.scope) {
            Self::Project
        } else {
            Self::Task
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Pinned => "pinned",
            Self::Project => "project",
            Self::Due => "due",
            Self::Cue => "cue",
            Self::Reload => "reload",
            Self::Correction => "correction",
            Self::Search => "search",
            Self::Read => "read",
            Self::History => "history",
        }
    }
}

pub(super) fn project_scope(scope: &str) -> bool {
    matches!(
        scope.to_ascii_lowercase().as_str(),
        "project" | "global" | "all" | "*" | "全局" | "整个项目"
    )
}

// Text corrections create new IDs. Check and scope details can also change in
// place, so a proof must match both the ID and the selected definition.
fn revision(entry: &Entry) -> Result<String> {
    let bytes = serde_json::to_vec(&(entry.id, &entry.draft, &entry.details))
        .map_err(|_| StoreError::InvalidMemory)?;
    Ok(blob::digest(&bytes))
}

fn number(run: u64) -> Result<i64> {
    i64::try_from(run).map_err(|_| StoreError::InvalidMemory)
}

pub struct TraceRow {
    pub run: i64,
    pub id: i64,
    pub reason: Option<String>,
    pub delivered: bool,
    pub cited: bool,
    pub snapshot: Option<String>,
}

pub struct MemoryTrace {
    pub rows: Vec<TraceRow>,
    pub truncated: bool,
}

impl Store {
    /// Keep the first reason across compaction, retries and repeated cues.
    pub fn select_memory(
        &self,
        session: &str,
        run: u64,
        audience: Audience,
        entries: &[(&Entry, SelectionReason)],
    ) -> Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let run = number(run)?;
        let tx = self.db.unchecked_transaction()?;
        for (entry, reason) in entries {
            tx.prepare_cached("INSERT OR IGNORE INTO memory_selection(session,run,entry,reason,local,revision) VALUES(?1,?2,?3,?4,?5,?6)")?
                .execute(params![session, run, entry.id, reason.name(), audience == Audience::Local, revision(entry)?])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Reconcile IDs parsed from complete host references in the actual
    /// sanitized request. An older segment can also supply a reference.
    pub fn dispatch_memory(
        &self,
        session: &str,
        run: u64,
        audience: Audience,
        ids: &[i64],
    ) -> Result<Vec<i64>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let run = number(run)?;
        if !self.history_allowed(session, audience)? {
            return Err(StoreError::InvalidMemory);
        }
        let tx = self.db.unchecked_transaction()?;
        let mut visible = Vec::new();
        for &id in ids {
            let Some(entry) = self.read_memory(id, audience)? else {
                continue;
            };
            // A carried ID must already have a host-recorded source. A
            // selection alone is insufficient evidence of a prepared item.
            let known = tx
                .prepare_cached("SELECT 1 FROM memory_use WHERE session=?1 AND entry=?2")?
                .exists(params![session, id])?;
            if !known {
                continue;
            }
            let version = revision(&entry)?;
            tx.prepare_cached("INSERT OR IGNORE INTO memory_selection(session,run,entry,reason,local,revision) VALUES(?1,?2,?3,'history',?4,?5)")?
                .execute(params![session, run, id, audience == Audience::Local, version])?;
            if tx.prepare_cached("UPDATE memory_selection SET delivered=1 WHERE session=?1 AND run=?2 AND entry=?3 AND revision=?4 AND local=?5")?
                .execute(params![session,run,id,version,audience == Audience::Local])? == 1 && !visible.contains(&id) {
                // A carried reference must not change the reload order.
                visible.push(id);
            }
        }
        tx.commit()?;
        Ok(visible)
    }

    /// Only a completed host verification on one candidate can substantiate
    /// an entry with exactly the same independently configured command.
    pub fn verify_memory(
        &self,
        session: &str,
        run: u64,
        audience: Audience,
        snapshot: &str,
        results: &[CheckResult],
    ) -> Result<()> {
        let Some(first) = results.first().and_then(|r| r.evidence.as_ref()) else {
            return Ok(());
        };
        if !blob::valid_hash(&first.inputs_sha256)
            || snapshot.len() != 40
            || !snapshot.bytes().all(|c| c.is_ascii_hexdigit())
            || !results.iter().all(|r| {
                r.verdict == Verdict::Passed
                    && r.evidence.as_ref().is_some_and(|proof| {
                        proof.verdict() == Verdict::Passed
                            && proof.snapshot == snapshot
                            && proof.baseline == first.baseline
                            && proof.inputs_sha256 == first.inputs_sha256
                            && proof.original.is_some() == first.original.is_some()
                    })
            })
            || !self.history_allowed(session, audience)?
        {
            return Ok(());
        }
        let run = number(run)?;
        let tx = self.db.unchecked_transaction()?;
        let sources = tx.prepare_cached(
            "SELECT entry,revision FROM memory_selection WHERE session=?1 AND run=?2 AND delivered AND local=?3"
        )?.query_map(params![session,run,audience == Audience::Local], |row| Ok((row.get::<_,i64>(0)?,row.get::<_,String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, version) in sources {
            let Some(entry) = self.usable_memory(id, audience)? else {
                continue;
            };
            let Some(command) = entry
                .details
                .check
                .as_ref()
                .and_then(super::Proof::as_command)
            else {
                continue;
            };
            if revision(&entry)? == version
                && results
                    .iter()
                    .any(|r| (r.check.shell, r.check.command.as_str()) == command)
            {
                tx.execute("UPDATE memory_selection SET snapshot=?4,inputs_sha256=?5 WHERE session=?1 AND run=?2 AND entry=?3",
                    params![session,run,id,snapshot, first.inputs_sha256])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Most recent 1,024 sources. A legacy load has no observed dispatch.
    pub fn memory_trace(&self, session: &str) -> Result<MemoryTrace> {
        let mut query = self.db.prepare(
            "SELECT s.run,s.entry,s.reason,s.local,s.revision,s.delivered,u.cited IS NOT NULL,s.snapshot
             FROM memory_selection s LEFT JOIN memory_use u USING(session,run,entry) WHERE s.session=?1
             UNION ALL
             SELECT u.run,u.entry,NULL,1,NULL,0,u.cited IS NOT NULL,NULL FROM memory_use u
             LEFT JOIN memory_selection s USING(session,run,entry)
             WHERE u.session=?1 AND s.entry IS NULL
             ORDER BY 1 DESC,2 LIMIT 1025"
        )?;
        let mut cursor = query.query([session])?;
        let mut trace = MemoryTrace {
            rows: vec![],
            truncated: false,
        };
        let mut scanned = 0;
        while let Some(row) = cursor.next()? {
            if scanned >= 1024 {
                trace.truncated = true;
                break;
            }
            scanned += 1;
            let id = row.get(1)?;
            let audience = if row.get::<_, bool>(3)? {
                Audience::Local
            } else {
                Audience::Cloud
            };
            let Some(entry) = self.read_memory(id, audience)? else {
                continue;
            };
            let version: Option<String> = row.get(4)?;
            let current = entry.state.is_none() && version.as_ref() == Some(&revision(&entry)?);
            trace.rows.push(TraceRow {
                run: row.get(0)?,
                id,
                reason: row.get(2)?,
                delivered: row.get(5)?,
                cited: row.get(6)?,
                snapshot: if current { row.get(7)? } else { None },
            });
        }
        Ok(trace)
    }
}
