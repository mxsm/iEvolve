//! What an entry says about itself besides its text. All of it is optional.
use super::{Entry, Result, Source, Store, StoreError, entry, index, rivals};
use crate::{redact::redact, search};
use rusqlite::{Connection, params};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};

/// Entries that apply now. The others keep their status, but only a search
/// finds them.
pub(super) const USABLE: &str = "status='active' AND doubt IS NULL
    AND (until IS NULL OR until>=date('now','localtime'))
    AND (due IS NULL OR due<=date('now','localtime'))";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Rule,
    Fact,
    Decision,
    Lesson,
    /// A pointer to a source, such as a document.
    Source,
    Todo,
}

/// How to find out whether an entry is still true.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Proof {
    File(String),
    Symbol { name: String, path: String },
    // Keep the original {"command":"..."} representation for POSIX sh.
    Command(String),
    PowerShell(String),
    Question(String),
}

impl Proof {
    pub fn command(shell: ievolve_core::CheckShell, source: String) -> Self {
        match shell {
            ievolve_core::CheckShell::PosixSh => Self::Command(source),
            ievolve_core::CheckShell::PowerShell => Self::PowerShell(source),
        }
    }

    pub fn as_command(&self) -> Option<(ievolve_core::CheckShell, &str)> {
        match self {
            Self::Command(text) => Some((ievolve_core::CheckShell::PosixSh, text)),
            Self::PowerShell(text) => Some((ievolve_core::CheckShell::PowerShell, text)),
            _ => None,
        }
    }
}

/// What brings up a to-do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum When {
    Date(String),
    Path(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Details {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<Kind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exceptions: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<Proof>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<When>,
}

/// Why an active entry is not a current fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Expired,
    /// The file or symbol in its check is gone.
    Gone,
    /// The command in its check failed.
    Failed,
}

fn valid(text: &str, max: usize) -> Result<()> {
    if text.trim().is_empty() || text.chars().count() > max || text.chars().any(char::is_control) {
        return Err(StoreError::InvalidMemory);
    }
    Ok(())
}

impl Details {
    pub(super) fn todo(&self) -> bool {
        self.kind == Some(Kind::Todo)
    }

    /// Mask keys in text for readers. A masked path or command would not work.
    fn prepare(mut self, db: &Connection, key: &SecretString) -> Result<Self> {
        let exact = |text: &str| -> Result<()> {
            valid(text, 500)?;
            if redact(text, key) != *text {
                return Err(StoreError::InvalidMemory);
            }
            Ok(())
        };
        let date = |text: &str| -> Result<()> {
            let real: bool = db.query_row("SELECT date(?1) IS ?1", [text], |r| r.get(0))?;
            real.then_some(()).ok_or(StoreError::InvalidMemory)
        };
        if let Some(text) = &mut self.exceptions {
            *text = redact(text.trim(), key);
            valid(text, 500)?;
        }
        match &mut self.check {
            Some(Proof::File(path)) => exact(path)?,
            Some(Proof::Symbol { name, path }) => {
                exact(name)?;
                exact(path)?;
                if name.contains(char::is_whitespace) || !name.contains(char::is_alphanumeric) {
                    return Err(StoreError::InvalidMemory);
                }
            }
            Some(Proof::Command(command) | Proof::PowerShell(command)) => exact(command)?,
            Some(Proof::Question(text)) => {
                *text = redact(text.trim(), key);
                valid(text, 500)?;
            }
            None => {}
        }
        if let Some(until) = &self.until {
            date(until)?;
        }
        match &self.when {
            Some(_) if !self.todo() => return Err(StoreError::InvalidMemory),
            Some(When::Date(due)) => date(due)?,
            Some(When::Path(path)) => {
                exact(path)?;
                if search::cue(path).is_none() {
                    return Err(StoreError::InvalidMemory);
                }
            }
            None => {}
        }
        Ok(self)
    }

    /// Write the details of an entry. What an earlier check or reminder found
    /// belongs to the earlier check or date.
    pub(super) fn save(&self, db: &Connection, id: i64) -> Result<()> {
        let name = |kind| match serde_json::to_value(kind) {
            Ok(serde_json::Value::String(name)) => Ok(name),
            _ => Err(StoreError::InvalidMemory),
        };
        let proof = self.check.as_ref().map(serde_json::to_string).transpose();
        let (due, place) = match &self.when {
            Some(When::Date(date)) => (Some(date), None),
            Some(When::Path(path)) => (None, Some(path)),
            None => (None, None),
        };
        db.execute(
            "UPDATE memory SET kind=?2,exceptions=?3,proof=?4,until=?5,due=?6,place=?7,
                checked=CASE WHEN proof IS ?4 THEN checked END,
                doubt=CASE WHEN proof IS ?4 THEN doubt END,
                reminded=CASE WHEN due IS ?6 THEN reminded END
            WHERE id=?1",
            params![
                id,
                self.kind.map(name).transpose()?,
                self.exceptions,
                proof.map_err(|_| StoreError::InvalidMemory)?,
                self.until,
                due,
                place
            ],
        )?;
        Ok(())
    }
}

impl Store {
    /// Replace the details of an entry. A session that loaded it was told its
    /// kind and exceptions, so changing these creates a new version.
    pub fn set_details(&self, id: i64, details: Details, key: &SecretString) -> Result<i64> {
        let details = details.prepare(&self.db, key)?;
        let old = entry(&self.db, id)?;
        if old.status == "retired" {
            return Err(StoreError::Missing);
        }
        let told = details.kind != old.details.kind || details.exceptions != old.details.exceptions;
        if told
            && self
                .db
                .prepare_cached("SELECT 1 FROM memory_use WHERE entry=?1")?
                .exists([id])?
        {
            let source = Source {
                replaces: Some(id),
                ..Source::USER
            };
            return self.add_memory(old.draft, key, source, Some(details));
        }
        let tx = self.db.unchecked_transaction()?;
        details.save(&tx, id)?;
        index(&tx, id, &old.draft, &details)?;
        // A to-do is no rule, so it neither waits for a rule nor blocks one.
        let status = match old.status.as_str() {
            "conflict" if details.todo() => "active",
            "active" if old.details.todo() && !details.todo() => {
                let others = rivals(&tx, &old.draft, &details, id)?;
                match others.iter().any(|e| e.status == "active") {
                    true => "conflict",
                    false => "active",
                }
            }
            same => same,
        };
        tx.execute(
            "UPDATE memory SET status=?1 WHERE id=?2",
            params![status, id],
        )?;
        tx.commit()?;
        Ok(id)
    }

    /// Record whether the file or symbol of an entry exists. Return whether
    /// that is new. An entry applies again as soon as its file is back.
    pub fn set_gone(&self, id: i64, gone: bool) -> Result<bool> {
        let sql = if gone {
            "UPDATE memory SET doubt='gone' WHERE id=?1 AND doubt IS NULL"
        } else {
            "UPDATE memory SET doubt=NULL WHERE id=?1 AND doubt='gone'"
        };
        Ok(self.db.execute(sql, [id])? == 1)
    }

    /// Record the result of a command, unless the user has changed the check.
    pub fn record_check(&self, id: i64, check: &Proof, passed: bool) -> Result<()> {
        if check.as_command().is_none() {
            return Err(StoreError::InvalidMemory);
        }
        let proof = serde_json::to_string(check).map_err(|_| StoreError::InvalidMemory)?;
        let sql = if passed {
            "UPDATE memory SET checked=unixepoch(),doubt=NULL WHERE id=?1 AND proof=?2 AND status!='retired'"
        } else {
            "UPDATE memory SET doubt='failed' WHERE id=?1 AND proof=?2 AND status!='retired'"
        };
        if self.db.execute(sql, params![id, proof])? == 0 {
            return Err(StoreError::Missing);
        }
        Ok(())
    }

    /// To-dos whose date has come and that no session has shown yet.
    pub fn due_todos(&self) -> Result<Vec<Entry>> {
        if !self.recall_enabled()? {
            return Ok(vec![]);
        }
        let ids = self
            .db
            .prepare(&format!(
                "SELECT id FROM memory WHERE {USABLE} AND due IS NOT NULL AND reminded IS NULL ORDER BY due,id"
            ))?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<i64>>>()?;
        ids.into_iter().map(|id| entry(&self.db, id)).collect()
    }

    /// The session keeps the text of the to-do in its record.
    pub fn set_reminded(&self, id: i64, session: &str) -> Result<()> {
        self.db.execute(
            "UPDATE memory SET reminded=?2 WHERE id=?1",
            params![id, session],
        )?;
        Ok(())
    }

    /// Whether this session showed a to-do.
    pub fn showed_todo(&self, session: &str) -> Result<bool> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM memory WHERE reminded=?1")?
            .exists([session])?)
    }

    /// A finished to-do stays in the history like an earlier version.
    pub fn finish_todo(&self, id: i64) -> Result<()> {
        let sql =
            "UPDATE memory SET status='retired' WHERE id=?1 AND kind='todo' AND status='active'";
        if self.db.execute(sql, [id])? == 0 {
            return Err(StoreError::Missing);
        }
        Ok(())
    }
}
