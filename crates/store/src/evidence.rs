//! Opt-in, project-local evidence. Never derive a user's words from a model response.
use crate::{Store, StoreError};
use ievolve_core::{Check, CheckResult, Verdict};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};

#[cfg(feature = "learning")]
mod checks;
#[cfg(test)]
mod tests;

pub const RETENTION_SECONDS: i64 = 30 * 24 * 60 * 60;
pub const INLINE_CHARS: usize = 4_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Goal,
    Requirement,
    Correction,
    Paste,
    Refusal,
    Check,
    Repair,
    /// A change in the project after the agent's. iEvolve cannot tell who made it.
    Edit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Evidence {
    pub id: i64,
    pub session: String,
    pub sequence: u64,
    pub collected_at: i64,
    pub kind: Kind,
    pub source: String,
    pub important: bool,
    pub text: String,
}

use crate::{blob, search};
use rusqlite::params;

impl Kind {
    fn source(self) -> &'static str {
        match self {
            Self::Goal | Self::Requirement | Self::Correction => "user",
            Self::Paste => "outside",
            Self::Refusal => "approval",
            Self::Check | Self::Repair => "verifier",
            Self::Edit => "project",
        }
    }
}

impl Store {
    /// Claim the first interactive prompt atomically. Even an interrupted
    /// prompt leaves collection disabled.
    pub fn claim_evidence_prompt(&self) -> Result<bool, StoreError> {
        Ok(self.db.execute(
            "INSERT OR IGNORE INTO evidence_consent(singleton,enabled) VALUES(1,0)",
            [],
        )? == 1)
    }

    /// The user saw the full notice, which covers later edits as well.
    pub fn set_collection(&self, allow: bool) -> Result<(), StoreError> {
        let tx = self.db.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO evidence_consent VALUES(1,?1,?1)
            ON CONFLICT(singleton) DO UPDATE SET enabled=excluded.enabled,edits=excluded.edits",
            [allow],
        )?;
        if !allow {
            // Edits made while collection is off are never compared.
            tx.execute("DELETE FROM agent_file", [])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn collecting(&self) -> Result<bool, StoreError> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM evidence_consent WHERE enabled=1")?
            .exists([])?)
    }

    /// Record the native verifier's receipt. Supply only checks explicitly
    /// requested by the user for this invocation, before merging project checks.
    pub fn collect_check(
        &self,
        session: &str,
        sequence: u64,
        result: &CheckResult,
        explicit: &[Check],
        key: &SecretString,
    ) -> Result<Option<i64>, StoreError> {
        let body = serde_json::to_string(result).map_err(|_| StoreError::Corrupt)?;
        let requested = result.verdict == Verdict::Failed && explicit.contains(&result.check);
        self.collect_entry(session, sequence, Kind::Check, &body, key, requested)
    }

    pub fn collect(
        &self,
        session: &str,
        sequence: u64,
        kind: Kind,
        text: &str,
        key: &SecretString,
    ) -> Result<Option<i64>, StoreError> {
        self.collect_entry(session, sequence, kind, text, key, false)
    }

    fn collect_entry(
        &self,
        session: &str,
        sequence: u64,
        kind: Kind,
        text: &str,
        key: &SecretString,
        _explicit_failure: bool,
    ) -> Result<Option<i64>, StoreError> {
        let allowed = match kind {
            Kind::Edit => self.watching_edits()? && !self.is_holdout_session(session)?,
            _ => self.collecting()?,
        };
        if !allowed {
            return Ok(None);
        }
        let sequence = i64::try_from(sequence).map_err(|_| StoreError::Corrupt)?;
        let safe = crate::redact::redact(text, key);
        let tx = self.db.unchecked_transaction()?;
        let (body, file) = if safe.chars().count() > INLINE_CHARS || safe.contains('\0') {
            let hash = blob::digest(safe.as_bytes());
            let dir = self.root.join("evidence");
            crate::private_dir(&dir)?;
            let known = tx
                .prepare_cached("SELECT 1 FROM evidence WHERE file=?1")?
                .exists([&hash])?;
            self.write_sealed(&dir, &hash, safe.as_bytes(), known)?;
            (None, Some(hash))
        } else {
            (Some(&safe), None)
        };
        let name = serde_json::to_value(kind).map_err(|_| StoreError::Corrupt)?;
        tx.execute(
            "INSERT INTO evidence(session,sequence,kind,source,body,file)
            VALUES(?1,?2,?3,?4,?5,?6)",
            params![session, sequence, name.as_str(), kind.source(), body, file],
        )?;
        let id = tx.last_insert_rowid();
        #[cfg(feature = "learning")]
        if _explicit_failure && safe == text && !self.is_holdout_session(session)? {
            self.mark_explicit_failure(id)?;
        }
        tx.execute(
            "INSERT INTO evidence_search(rowid,terms) VALUES(?1,?2)",
            params![id, search::terms(&safe).join(" ")],
        )?;
        tx.commit()?;
        Ok(Some(id))
    }

    /// Export in collection order, or rank by FTS relevance for a search.
    pub fn evidence(&self, search: Option<&str>) -> Result<Vec<Evidence>, StoreError> {
        let (tail, query) = match search {
            Some(s) => {
                let Some(q) = search::query(s, " AND ") else {
                    return Ok(vec![]);
                };
                (
                    "JOIN evidence_search ON evidence_search.rowid=e.id WHERE evidence_search MATCH ?1 ORDER BY rank,e.id",
                    Some(q),
                )
            }
            None => ("ORDER BY e.id", None),
        };
        let mut statement=self.db.prepare(&format!("SELECT e.id,session,sequence,collected_at,kind,source,important,body,file FROM evidence e {tail}"))?;
        let mut rows = statement.query(rusqlite::params_from_iter(query))?;
        let mut entries = vec![];
        while let Some(r) = rows.next()? {
            entries.push(self.evidence_row(r)?);
        }
        Ok(entries)
    }

    /// The journal identifies the precise input of a task. A resumed run's
    /// input can be a requirement or a correction. Pasted text is outside data.
    #[cfg(feature = "learning")]
    pub fn task_goal(&self, session: &str, id: i64) -> Result<String, StoreError> {
        let mut query = self.db.prepare(
            "SELECT body FROM evidence WHERE session=?1 AND id=?2 AND source='user'
             AND kind IN ('goal','requirement','correction') AND file IS NULL",
        )?;
        let mut rows = query.query(params![session, id])?;
        Ok(rows.next()?.ok_or(StoreError::Missing)?.get(0)?)
    }

    pub(crate) fn evidence_row(&self, r: &rusqlite::Row<'_>) -> Result<Evidence, StoreError> {
        let text = match r.get::<_, Option<String>>(7)? {
            Some(body) => body,
            None => self.evidence_file(&r.get::<_, String>(8)?)?,
        };
        Ok(Evidence {
            id: r.get(0)?,
            session: r.get(1)?,
            sequence: r
                .get::<_, i64>(2)?
                .try_into()
                .map_err(|_| StoreError::Corrupt)?,
            collected_at: r.get(3)?,
            kind: serde_json::from_value(serde_json::Value::String(r.get(4)?))
                .map_err(|_| StoreError::Corrupt)?,
            source: r.get(5)?,
            important: r.get(6)?,
            text,
        })
    }

    pub(crate) fn evidence_file(&self, hash: &str) -> Result<String, StoreError> {
        if !blob::valid_hash(hash) {
            return Err(StoreError::Corrupt);
        }
        let dir = self.root.join("evidence");
        crate::check_dir(&dir)?;
        String::from_utf8(self.verified_bytes(&dir.join(hash), hash)?)
            .map_err(|_| StoreError::Corrupt)
    }

    pub(crate) fn expire_evidence(&self) -> Result<usize, StoreError> {
        let now: i64 = self.db.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
        self.expire_before(now - RETENTION_SECONDS)
    }

    fn expire_before(&self, cutoff: i64) -> Result<usize, StoreError> {
        let tx = self.db.unchecked_transaction()?;
        tx.execute("DELETE FROM agent_file WHERE changed <= ?1", [cutoff])?;
        let count = tx.execute(
            "DELETE FROM evidence WHERE collected_at <= ?1
             AND NOT EXISTS (SELECT 1 FROM evidence_link WHERE evidence_id=evidence.id)
             AND NOT EXISTS (SELECT 1 FROM pack_evidence WHERE evidence_id=evidence.id)",
            [cutoff],
        )?;
        if count > 0 {
            tx.execute(
                "DELETE FROM evidence_search WHERE rowid NOT IN (SELECT id FROM evidence)",
                [],
            )?;
        }
        tx.commit()?;
        if count > 0 {
            self.db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
        }
        self.cleanup_evidence_files()?;
        Ok(count)
    }

    pub(crate) fn cleanup_evidence_files(&self) -> Result<(), StoreError> {
        let dir = self.root.join("evidence");
        if dir.try_exists()? {
            let mut used = self
                .db
                .prepare_cached("SELECT 1 FROM evidence WHERE file=?1")?;
            blob::cleanup_files(&dir, |hash| Ok(used.exists([hash])?))?;
        }
        Ok(())
    }
}
