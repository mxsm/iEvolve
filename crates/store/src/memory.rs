//! Versioned project memory. Only the controller can confirm a candidate.
use crate::{Store, StoreError};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};

#[cfg(test)]
mod baseline;
#[cfg(feature = "learning")]
mod consolidation;
#[cfg(feature = "learning")]
pub use consolidation::Decision;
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
    #[serde(flatten)]
    pub details: Details,
    pub source: String,
    /// Who or what confirmed the entry, and when.
    pub known: String,
    pub status: String,
    /// Set if the entry is active but not a current fact.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<State>,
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
    /// The entry, its other versions and copies with the same text.
    pub entries: Vec<i64>,
    /// Sources of these entries, and evidence that repeats their text.
    pub evidence: Vec<i64>,
    pub sessions: Vec<Conversation>,
    /// Entries that stay but were also based on the deleted evidence.
    pub unlinked: Vec<i64>,
    /// Unconfirmed notes that the agent wrote in these conversations. They may
    /// repeat the deleted text, so the user decides.
    pub notes: Vec<i64>,
    pub outside_control: Vec<String>,
}

/// A saved conversation to erase, and what it has to do with the entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Conversation {
    pub id: String,
    pub reason: &'static str,
}

mod attribution;
pub use attribution::{MemoryTrace, SelectionReason, TraceRow};
mod delete;
mod details;
mod recall;
use crate::{redact::redact, search};
pub use details::{Details, Kind, Proof, State, When};
pub use recall::InitialMemory;
use rusqlite::{Connection, OptionalExtension, params};

/// Plain sentences that share at least half of their words may conflict.
const SIMILAR: f64 = 0.5;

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
    pub(crate) fn prepare(mut self, key: &SecretString) -> Result<Self> {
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

    /// Whether two entries give different versions of one rule. The first cue
    /// names the rule within a topic and scope. A plain sentence has no such
    /// name, so compare its words. A person decides every possible conflict.
    fn disagrees(&self, other: &Self) -> bool {
        let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
        if self.text == other.text
            || !same(&self.topic, &other.topic)
            || !same(&self.scope, &other.scope)
        {
            return false;
        }
        if self.plain() || other.plain() {
            return search::overlap(&self.text, &other.text) >= SIMILAR;
        }
        self.subject() == other.subject()
    }

    // Earlier versions used the first word of a plain sentence as its cue.
    fn plain(&self) -> bool {
        self.cues.is_empty()
            || self.topic == "General"
                && self.scope == "project"
                && self.cues.len() == 1
                && self.text.split_whitespace().next() == Some(self.cues[0].as_str())
    }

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
        self.add_memory(draft, key, Source::USER, None)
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
            None,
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
            None,
        )
    }

    /// The details stay, because a correction is about the text.
    pub fn correct_memory(&self, id: i64, draft: Draft, key: &SecretString) -> Result<i64> {
        self.add_memory(
            draft,
            key,
            Source {
                replaces: Some(id),
                ..Source::USER
            },
            None,
        )
    }

    /// `changed` holds new details for the same text as before.
    fn add_memory(
        &self,
        draft: Draft,
        key: &SecretString,
        source: Source<'_>,
        changed: Option<Details>,
    ) -> Result<i64> {
        let draft = draft.prepare(key)?;
        let subject = draft.subject();
        let tx = self.db.unchecked_transaction()?;
        let mut sharing = if self.sharing_enabled()? {
            "allowed"
        } else {
            "pending"
        };
        // The user already accepted these next to the entry being replaced.
        let mut accepted = vec![];
        let mut details = Details::default();
        if let Some(id) = source.replaces {
            let old = entry(&tx, id)?;
            if old.status == "retired" {
                return Err(StoreError::Missing);
            }
            if old.sharing == "local" {
                sharing = "local";
            }
            if old.status == "active" {
                accepted = rivals(&tx, &old.draft, &old.details, id)?;
            }
            details = old.details;
        }
        let same_text = changed.is_some();
        let details = changed.unwrap_or(details);
        let confirmed = source.kind == "user";
        let status = if !confirmed {
            "candidate"
        } else if rivals(&tx, &draft, &details, source.replaces.unwrap_or(0))?
            .iter()
            .any(|e| e.status == "active" && !accepted.iter().any(|a| a.id == e.id))
        {
            "conflict"
        } else {
            "active"
        };
        let cues = serde_json::to_string(&draft.cues).map_err(|_| StoreError::InvalidMemory)?;
        let insert = "INSERT INTO memory(topic,text,scope,cues,subject,source,confirmed,status,sharing,replaces,origin,confirmed_at)
                      VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,CASE WHEN ?7 THEN unixepoch() END)";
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
        details.save(&tx, id)?;
        if let Some(old) = source.replaces {
            retire(&tx, old, id)?;
            if same_text {
                tx.execute(
                    "UPDATE memory SET pinned=(SELECT pinned FROM memory WHERE id=?2) WHERE id=?1",
                    [id, old],
                )?;
                tx.execute(
                    "INSERT INTO evidence_link SELECT ?1,evidence_id FROM evidence_link WHERE memory_id=?2",
                    [id, old],
                )?;
            }
        }
        if let Some(proof) = source.evidence {
            tx.execute(
                "INSERT INTO evidence_link(memory_id,evidence_id) VALUES(?1,?2)",
                params![id, proof],
            )?;
        }
        index(&tx, id, &draft, &details)?;
        tx.commit()?;
        Ok(id)
    }

    /// Other current versions of the rule in this entry.
    pub fn rivals(&self, id: i64) -> Result<Vec<Entry>> {
        let item = entry(&self.db, id)?;
        rivals(&self.db, &item.draft, &item.details, id)
    }

    /// Accept a candidate, settle a conflict in favor of this entry, or say
    /// that it is still true. An accepted candidate waits if it disagrees with
    /// an active entry.
    pub fn confirm_memory(&self, id: i64) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        let item = entry(&tx, id)?;
        let others = rivals(&tx, &item.draft, &item.details, id)?;
        let waiting = |e: &Entry| e.status == "conflict";
        let resolved = match item.status.as_str() {
            "candidate" if others.iter().any(|e| e.status == "active") => "conflict",
            "candidate" => "active",
            // Keep the older rule and drop the versions that were waiting.
            "active" => {
                for other in others.iter().filter(|e| waiting(e)) {
                    retire(&tx, other.id, id)?;
                }
                "active"
            }
            "conflict" => {
                for other in &others {
                    retire(&tx, other.id, id)?;
                }
                "active"
            }
            _ => return Err(StoreError::Missing),
        };
        tx.execute(
            "UPDATE memory SET confirmed=1,confirmed_at=unixepoch(),doubt=NULL,status=?1 WHERE id=?2",
            params![resolved, id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The user says that both rules apply.
    pub fn keep_memory(&self, id: i64) -> Result<()> {
        let sql = "UPDATE memory SET status='active' WHERE id=?1 AND status='conflict'";
        if self.db.execute(sql, [id])? == 0 {
            return Err(StoreError::Missing);
        }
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

    /// Earlier versions become local too. A session that loaded one of them
    /// must not send its history again.
    pub fn memory_local(&self, id: i64) -> Result<()> {
        let sql = "WITH RECURSIVE version(id) AS (
                SELECT ?1 UNION SELECT m.id FROM memory m JOIN version v ON m.replaced_by=v.id
            ) UPDATE memory SET sharing='local' WHERE id IN version";
        if self.db.execute(sql, [id])? == 0 {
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

fn retire(db: &Connection, id: i64, by: i64) -> Result<()> {
    db.execute(
        "UPDATE memory SET status='retired',replaced_by=?2 WHERE id=?1",
        [id, by],
    )?;
    Ok(())
}

/// Replace the words that a search can find.
fn index(db: &Connection, id: i64, draft: &Draft, details: &Details) -> Result<()> {
    let input = format!(
        "{} {} {} {} {}",
        draft.topic,
        draft.text,
        draft.scope,
        draft.cues.join(" "),
        details.exceptions.as_deref().unwrap_or_default()
    );
    db.execute("DELETE FROM memory_search WHERE rowid=?1", [id])?;
    db.execute(
        "INSERT INTO memory_search(rowid,terms) VALUES(?1,?2)",
        params![id, search::terms(&input).join(" ")],
    )?;
    Ok(())
}

fn rivals(db: &Connection, draft: &Draft, details: &Details, id: i64) -> Result<Vec<Entry>> {
    if details.todo() {
        return Ok(vec![]);
    }
    let sql = "SELECT id FROM memory WHERE status IN ('active','conflict') AND id<>?1 ORDER BY id";
    let ids = db
        .prepare_cached(sql)?
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    let mut found = vec![];
    for other in ids {
        let other = entry(db, other)?;
        if !other.details.todo() && draft.disagrees(&other.draft) {
            found.push(other);
        }
    }
    Ok(found)
}

fn entry(db: &Connection, id: i64) -> Result<Entry> {
    let sql = "SELECT topic,text,scope,cues,source,status,pinned,sharing,created,replaces,
               kind,exceptions,proof,until,due,place,doubt,coalesce(until<date('now','localtime'),0),confirmed,
               date(confirmed_at,'unixepoch','localtime'),date(checked,'unixepoch','localtime')
               FROM memory WHERE id=?1";
    let mut item = db
        .prepare_cached(sql)?
        .query_row([id], |r| {
            let cues: String = r.get(3)?;
            let cues = serde_json::from_str(&cues).map_err(|_| rusqlite::Error::InvalidQuery)?;
            let kind = r.get::<_, Option<String>>(10)?.map(serde_json::Value::from);
            let kind = kind.map(serde_json::from_value).transpose();
            let proof = r.get::<_, Option<String>>(12)?;
            let proof = proof.map(|p| serde_json::from_str(&p)).transpose();
            let when = match (r.get(14)?, r.get(15)?) {
                (Some(date), _) => Some(When::Date(date)),
                (None, Some(path)) => Some(When::Path(path)),
                (None, None) => None,
            };
            let status: String = r.get(5)?;
            let state = match r.get::<_, Option<String>>(16)?.as_deref() {
                _ if status != "active" => None,
                Some("gone") => Some(State::Gone),
                Some(_) => Some(State::Failed),
                None => r.get::<_, bool>(17)?.then_some(State::Expired),
            };
            let on = |date: Option<String>| date.map(|d| format!(" on {d}")).unwrap_or_default();
            let mut known = match r.get(18)? {
                true => format!("confirmed by the user{}", on(r.get(19)?)),
                false => "not confirmed".into(),
            };
            if let Some(date) = r.get(20)? {
                known.push_str(&format!(", its check passed{}", on(Some(date))));
            }
            Ok(Entry {
                id,
                draft: Draft {
                    topic: r.get(0)?,
                    text: r.get(1)?,
                    scope: r.get(2)?,
                    cues,
                },
                details: Details {
                    kind: kind.map_err(|_| rusqlite::Error::InvalidQuery)?,
                    exceptions: r.get(11)?,
                    check: proof.map_err(|_| rusqlite::Error::InvalidQuery)?,
                    until: r.get(13)?,
                    when,
                },
                source: r.get(4)?,
                known,
                status,
                state,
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
