//! Versioned project memory. Only the controller can confirm a candidate.
use crate::{Store, StoreError};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};

#[cfg(test)]
mod baseline;
#[cfg(test)]
mod tests;

type Result<T> = std::result::Result<T, StoreError>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub topic: String,
    pub text: String,
    pub scope: String,
    pub cues: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub id: i64,
    #[serde(flatten)]
    pub draft: Draft,
    pub source: String,
    pub status: String,
    pub pinned: bool,
    pub sharing: String,
    pub created: i64,
    pub replaces: Option<i64>,
    pub evidence: Vec<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    Local,
    Cloud,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recall {
    Start,
    Match,
    Search,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Deletion {
    pub target: i64,
    pub entries: Vec<i64>,
    pub evidence: Vec<i64>,
    pub sessions: Vec<String>,
    pub outside_control: Vec<String>,
}

mod delete;
mod recall;
use crate::{redact::redact, search};
use rusqlite::{Connection, OptionalExtension, params};

struct Source<'a> {
    kind: &'static str,
    origin: Option<&'a str>,
    evidence: Option<i64>,
    replaces: Option<i64>,
}
impl Source<'_> {
    const USER: Self = Self {
        kind: "user",
        origin: None,
        evidence: None,
        replaces: None,
    };
}

impl Draft {
    fn prepare(mut self, key: &SecretString) -> Result<Self> {
        let clean = |input: &str, max: usize| -> Result<String> {
            let masked = redact(input.trim(), key);
            if masked.is_empty()
                || masked.chars().count() > max
                || masked.chars().any(char::is_control)
            {
                return Err(StoreError::InvalidMemory);
            }
            Ok(masked)
        };
        self.topic = clean(&self.topic, 80)?;
        self.text = clean(&self.text, 500)?;
        self.scope = clean(&self.scope, 200)?;
        if self.cues.len() > 16 {
            return Err(StoreError::InvalidMemory);
        }
        for cue in &mut self.cues {
            *cue = clean(cue, 160)?;
        }
        Ok(self)
    }

    // The first cue identifies the particular rule within a topic and scope.
    // Ambiguity always goes to a person, including possible false positives.
    fn subject(&self) -> String {
        format!(
            "{}\n{}\n{}",
            self.topic,
            self.scope,
            self.cues.first().map(String::as_str).unwrap_or_default()
        )
        .to_lowercase()
    }
}

impl Store {
    pub fn remember(&self, draft: Draft, key: &SecretString) -> Result<i64> {
        self.add_memory(draft, key, Source::USER)
    }

    pub fn note(&self, draft: Draft, session: &str, key: &SecretString) -> Result<i64> {
        self.add_memory(
            draft,
            key,
            Source {
                kind: "model",
                origin: Some(session),
                ..Source::USER
            },
        )
    }

    pub fn from_evidence(&self, id: i64, draft: Draft, key: &SecretString) -> Result<i64> {
        let outside: bool = self.db.query_row(
            "SELECT source='outside' FROM evidence WHERE id=?1",
            [id],
            |r| r.get(0),
        )?;
        let kind = if outside { "outside" } else { "evidence" };
        self.add_memory(
            draft,
            key,
            Source {
                kind,
                evidence: Some(id),
                ..Source::USER
            },
        )
    }

    pub fn correct_memory(&self, id: i64, draft: Draft, key: &SecretString) -> Result<i64> {
        self.add_memory(
            draft,
            key,
            Source {
                replaces: Some(id),
                ..Source::USER
            },
        )
    }

    fn add_memory(&self, draft: Draft, key: &SecretString, source: Source<'_>) -> Result<i64> {
        let draft = draft.prepare(key)?;
        let subject = draft.subject();
        let tx = self.db.unchecked_transaction()?;
        let mut sharing = if self.sharing_enabled()? {
            "allowed"
        } else {
            "pending"
        };
        if let Some(id) = source.replaces {
            let old: String = tx.query_row(
                "SELECT sharing FROM memory WHERE id=?1 AND status<>'retired'",
                [id],
                |r| r.get(0),
            )?;
            if old == "local" {
                sharing = "local";
            }
            tx.execute("UPDATE memory SET status='retired' WHERE id=?1", [id])?;
        }
        let confirmed = source.kind == "user";
        let status = if !confirmed {
            "candidate"
        } else if tx.execute(
            "UPDATE memory SET status='conflict' WHERE subject=?1
            AND status IN ('active','conflict') AND (text<>?2 OR status='conflict')",
            params![subject, draft.text],
        )? > 0
        {
            "conflict"
        } else {
            "active"
        };
        let cues = serde_json::to_string(&draft.cues).map_err(|_| StoreError::InvalidMemory)?;
        let insert = "INSERT INTO memory(topic,text,scope,cues,subject,source,confirmed,status,sharing,replaces,origin)
                      VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)";
        tx.execute(
            insert,
            params![
                draft.topic,
                draft.text,
                draft.scope,
                cues,
                subject,
                source.kind,
                confirmed,
                status,
                sharing,
                source.replaces,
                source.origin
            ],
        )?;
        let id = tx.last_insert_rowid();
        if let Some(proof) = source.evidence {
            tx.execute(
                "INSERT INTO evidence_link(memory_id,evidence_id) VALUES(?1,?2)",
                params![id, proof],
            )?;
        }
        let input = format!(
            "{} {} {} {}",
            draft.topic,
            draft.text,
            draft.scope,
            draft.cues.join(" ")
        );
        tx.execute(
            "INSERT INTO memory_search(rowid,terms) VALUES(?1,?2)",
            params![id, search::terms(&input).join(" ")],
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn confirm_memory(&self, id: i64) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        let (subject, status): (String, String) = tx.query_row(
            "SELECT subject,status FROM memory WHERE id=?1 AND status IN ('conflict','candidate')",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let retire_others = "UPDATE memory SET status='retired'
                 WHERE subject=?1 AND status='conflict' AND id<>?2";
        let mark_conflicts = "UPDATE memory SET status='conflict'
                 WHERE subject=?1 AND status IN ('active','conflict')";
        let resolved = if status == "conflict" {
            tx.execute(retire_others, params![subject, id])?;
            "active"
        } else if tx.execute(mark_conflicts, [subject])? > 0 {
            "conflict"
        } else {
            "active"
        };
        tx.execute(
            "UPDATE memory SET confirmed=1,status=?1 WHERE id=?2",
            params![resolved, id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn pin_memory(&self, id: i64, pin: bool) -> Result<()> {
        if self
            .db
            .execute("UPDATE memory SET pinned=?1 WHERE id=?2", params![pin, id])?
            == 0
        {
            return Err(StoreError::Missing);
        }
        Ok(())
    }

    pub fn memory_local(&self, id: i64) -> Result<()> {
        if self
            .db
            .execute("UPDATE memory SET sharing='local' WHERE id=?1", [id])?
            == 0
        {
            return Err(StoreError::Missing);
        }
        Ok(())
    }

    pub fn allow_new_memory(&self, allow: bool) -> Result<()> {
        self.db
            .execute("UPDATE memory_settings SET allow_new=?1", [allow])?;
        Ok(())
    }
    pub fn sharing_enabled(&self) -> Result<bool> {
        Ok(self
            .db
            .query_row("SELECT allow_new FROM memory_settings", [], |r| r.get(0))?)
    }

    pub fn share_older(&self, allow: bool) -> Result<()> {
        if allow && !self.sharing_enabled()? {
            return Err(StoreError::InvalidMemory);
        }
        self.db.execute(
            "UPDATE memory SET sharing=?1 WHERE sharing='pending'",
            [if allow { "allowed" } else { "local" }],
        )?;
        Ok(())
    }
    pub fn set_recall(&self, on: bool) -> Result<()> {
        self.db
            .execute("UPDATE memory_settings SET recall=?1,tools=?1", [on])?;
        Ok(())
    }
    pub fn recall_enabled(&self) -> Result<bool> {
        Ok(self
            .db
            .query_row("SELECT recall FROM memory_settings", [], |r| r.get(0))?)
    }

    /// Controller view includes candidates, conflicts and superseded versions.
    pub fn entries(&self) -> Result<Vec<Entry>> {
        let ids = self
            .db
            .prepare("SELECT id FROM memory ORDER BY topic,id")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<i64>>>()?;
        ids.into_iter().map(|id| entry(&self.db, id)).collect()
    }
}

fn entry(db: &Connection, id: i64) -> Result<Entry> {
    let sql = "SELECT topic,text,scope,cues,source,status,pinned,sharing,created,replaces
               FROM memory WHERE id=?1";
    let mut item = db
        .prepare_cached(sql)?
        .query_row([id], |r| {
            let cues: String = r.get(3)?;
            let cues = serde_json::from_str(&cues).map_err(|_| rusqlite::Error::InvalidQuery)?;
            Ok(Entry {
                id,
                draft: Draft {
                    topic: r.get(0)?,
                    text: r.get(1)?,
                    scope: r.get(2)?,
                    cues,
                },
                source: r.get(4)?,
                status: r.get(5)?,
                pinned: r.get(6)?,
                sharing: r.get(7)?,
                created: r.get(8)?,
                replaces: r.get(9)?,
                evidence: vec![],
            })
        })
        .optional()?
        .ok_or(StoreError::Missing)?;
    item.evidence = db
        .prepare_cached(
            "SELECT evidence_id FROM evidence_link WHERE memory_id=?1 ORDER BY evidence_id",
        )?
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(item)
}
