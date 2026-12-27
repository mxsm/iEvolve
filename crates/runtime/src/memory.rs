//! Local controller operations. Model tools do not dispatch these commands.
pub(crate) mod recall;
use crate::CloudAccess;
use ievolve_core::RunError;
pub use ievolve_store::memory::Deletion;
use ievolve_store::memory::{Draft, Entry};
use ievolve_store::{Store, StoreError, credentials::CredentialError};
use secrecy::SecretString;
use std::{collections::BTreeMap, path::Path};

#[derive(Debug, Default)]
pub struct MemoryView {
    pub lines: Vec<String>,
    pub deletion: Option<Deletion>,
}

type Result<T> = std::result::Result<T, RunError>;
fn invalid() -> RunError {
    RunError {
        code: "invalid_memory_command".into(),
    }
}

pub(crate) fn store_error(err: StoreError) -> RunError {
    let code = match err {
        StoreError::Busy => "memory_busy",
        StoreError::Missing => "memory_missing",
        StoreError::InvalidMemory => "invalid_memory_command",
        _ => "memory_store_unavailable",
    };
    RunError { code: code.into() }
}
fn id(token: &str) -> Result<i64> {
    token
        .parse::<i64>()
        .ok()
        .filter(|x| *x > 0)
        .ok_or_else(invalid)
}
fn parse(text: &str) -> Result<Draft> {
    let fields = text.splitn(4, '|').map(str::trim).collect::<Vec<_>>();
    match fields.as_slice() {
        [body] if !body.is_empty() => Ok(Draft {
            topic: "General".into(),
            scope: "project".into(),
            text: body.to_string(),
            cues: vec![],
        }),
        [topic, scope, cues, body] => Ok(Draft {
            topic: topic.to_string(),
            scope: scope.to_string(),
            text: body.to_string(),
            cues: cues
                .split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_owned)
                .collect(),
        }),
        _ => Err(invalid()),
    }
}
fn json<T: serde::Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|_| invalid())
}
fn find(store: &Store, id: i64) -> Result<Entry> {
    store
        .entries()
        .map_err(store_error)?
        .into_iter()
        .find(|entry| entry.id == id)
        .ok_or_else(|| store_error(StoreError::Missing))
}

fn preview(store: &Store, plan: &Deletion) -> Result<Vec<String>> {
    let text = |id: i64| -> Result<String> {
        Ok(format!("#{id} {}", json(&find(store, id)?.draft.text)?))
    };
    let mut lines = vec![format!("Permanently delete #{}?", plan.target)];
    for id in &plan.entries {
        lines.push(format!("Entry {}", text(*id)?));
    }
    if !plan.evidence.is_empty() {
        lines.push(format!(
            "Evidence {:?}  The source of these entries, or text that repeats them",
            plan.evidence
        ));
    }
    for session in &plan.sessions {
        lines.push(format!("Conversation {}  {}", session.id, session.reason));
    }
    if !plan.unlinked.is_empty() {
        lines.push(format!(
            "Entries {:?} stay but lose their link to this evidence",
            plan.unlinked
        ));
    }
    if !plan.notes.is_empty() {
        lines.push(
            "The agent wrote these unconfirmed notes in the same conversations. They may repeat the deleted text:".into(),
        );
        for id in &plan.notes {
            lines.push(format!("Note {}", text(*id)?));
        }
    }
    for item in &plan.outside_control {
        lines.push(format!("Not deleted: {item}"));
    }
    Ok(lines)
}

impl MemoryView {
    fn line(text: String) -> Self {
        Self {
            lines: vec![text],
            deletion: None,
        }
    }
    fn show(store: &Store, entry: &Entry) -> Result<Self> {
        let title = &entry.draft;
        let pin = if entry.pinned { " · pinned" } else { "" };
        let replaces = entry
            .replaces
            .map(|id| format!(" · replaces #{id}"))
            .unwrap_or_default();
        let mut result = Self::line(format!(
            "#{} · {} · {}{} · {} · {}{}",
            entry.id,
            json(&title.topic)?,
            entry.status,
            pin,
            entry.source,
            entry.sharing,
            replaces
        ));
        result.lines.push(format!(
            "{}  Scope {}  Cues {}",
            json(&title.text)?,
            json(&title.scope)?,
            json(&title.cues)?
        ));
        if !entry.evidence.is_empty() {
            result.lines.push(format!("Evidence {:?}", entry.evidence));
        }
        if entry.status == "conflict" {
            let id = entry.id;
            let mut current = None;
            for other in store.rivals(id).map_err(store_error)? {
                let state = if other.status == "active" {
                    current.get_or_insert(other.id);
                    "Still applies"
                } else {
                    "Also waiting"
                };
                result.lines.push(format!(
                    "{state}: #{} {}",
                    other.id,
                    json(&other.draft.text)?
                ));
            }
            result.lines.push(match current {
                Some(old) => format!(
                    "Which rule should apply? /memory confirm {id} replaces the old one. /memory confirm {old} keeps it. /memory keep {id} applies both."
                ),
                None => format!("Use /memory confirm {id} to apply this entry."),
            });
        }
        Ok(result)
    }
}

impl CloudAccess {
    pub fn older_memories(&self, p: &Path) -> Result<usize> {
        if self.consent.state_root(p, false).is_err()
            || !self.consent.memory_allowed(p).map_err(|_| invalid())?
        {
            return Ok(0);
        }
        Ok(self
            .project_store(p)?
            .entries()
            .map_err(store_error)?
            .iter()
            .filter(|e| e.sharing == "pending")
            .count())
    }

    pub fn decide_older(&self, p: &Path, yes: bool) -> Result<()> {
        self.project_store(p)?.share_older(yes).map_err(store_error)
    }

    /// Run a plan that the user approved. `notes` also deletes the unconfirmed
    /// notes that the plan lists, which needs its own approval.
    pub fn forget_memory(&self, p: &Path, plan: &Deletion, notes: bool) -> Result<MemoryView> {
        let store = self.project_store(p)?;
        let report = store.forget(plan, notes).map_err(store_error)?;
        Ok(MemoryView::line(format!("Deleted {}", json(&report)?)))
    }

    fn memory_key(&self, store: &Store) -> Result<SecretString> {
        if store.sharing_enabled().map_err(store_error)? {
            match self.credentials.get(crate::access::NAME) {
                Ok(key) => return Ok(key),
                Err(CredentialError::Missing) => {}
                Err(_) => {
                    return Err(RunError {
                        code: "credential_unavailable".into(),
                    });
                }
            }
        }
        Ok("".into())
    }

    /// Only dispatch typed controller commands here. Never pass model output,
    /// terminal paste events or repository text through this parser.
    pub fn memory_command(&self, p: &Path, line: &str) -> Result<MemoryView> {
        let line = line.trim();
        let store = self.project_store(p)?;
        if let Some(body) = line.strip_prefix("/remember ") {
            let id = store
                .remember(parse(body)?, &self.memory_key(&store)?)
                .map_err(store_error)?;
            return MemoryView::show(&store, &find(&store, id)?);
        }
        let mut words = line.splitn(4, ' ');
        if words.next() != Some("/memory") {
            return Err(invalid());
        }
        let parts = words.collect::<Vec<_>>();
        match parts.as_slice() {
            [] | ["list"] | ["export"] => {
                let mut result = MemoryView::default();
                for entry in store.entries().map_err(store_error)? {
                    if parts == ["export"] {
                        result.lines.push(json(&entry)?);
                    } else {
                        result.lines.extend(MemoryView::show(&store, &entry)?.lines);
                    }
                }
                Ok(result)
            }
            ["off"] | ["on"] => {
                store.set_recall(parts[0] == "on").map_err(store_error)?;
                Ok(MemoryView::line(format!("Recall {}", parts[0])))
            }
            ["status"] => Ok(MemoryView::line(json(&serde_json::json!({
                "recall":store.recall_enabled().map_err(store_error)?,
                "new_memory_openai":store.sharing_enabled().map_err(store_error)?
            }))?)),
            ["used", session] => {
                let mut runs = BTreeMap::<i64, (Vec<i64>, Vec<i64>)>::new();
                for (run, id, cited) in store.loaded_memory(session).map_err(store_error)? {
                    let (loaded, used) = runs.entry(run).or_default();
                    loaded.push(id);
                    used.extend(cited.then_some(id));
                }
                let mut view = MemoryView::default();
                for (run, (loaded, used)) in runs {
                    view.lines.push(json(
                        &serde_json::json!({"run":run,"loaded":loaded,"used":used}),
                    )?);
                }
                Ok(view)
            }
            ["show", n] => MemoryView::show(&store, &find(&store, id(n)?)?),
            ["source", n] => {
                let entry = find(&store, id(n)?)?;
                let mut view = MemoryView::show(&store, &entry)?;
                for proof in store.evidence(None).map_err(store_error)? {
                    if entry.evidence.contains(&proof.id) {
                        view.lines.push(json(&proof)?);
                    }
                }
                Ok(view)
            }
            [action @ ("pin" | "unpin" | "local" | "confirm" | "keep"), n] => {
                let item = id(n)?;
                match *action {
                    "local" => store.memory_local(item),
                    "confirm" => store.confirm_memory(item),
                    "keep" => store.keep_memory(item),
                    _ => store.pin_memory(item, *action == "pin"),
                }
                .map_err(store_error)?;
                MemoryView::show(&store, &find(&store, item)?)
            }
            ["correct", n, body] => {
                let previous = find(&store, id(n)?)?;
                let draft = if body.contains('|') {
                    parse(body)?
                } else {
                    Draft {
                        text: body.to_string(),
                        ..previous.draft
                    }
                };
                let next = store
                    .correct_memory(previous.id, draft, &self.memory_key(&store)?)
                    .map_err(store_error)?;
                MemoryView::show(&store, &find(&store, next)?)
            }
            ["candidate", proof, body] => {
                let next = store
                    .from_evidence(id(proof)?, parse(body)?, &self.memory_key(&store)?)
                    .map_err(store_error)?;
                MemoryView::show(&store, &find(&store, next)?)
            }
            ["delete", n] => {
                let plan = store.deletion(id(n)?).map_err(store_error)?;
                Ok(MemoryView {
                    lines: preview(&store, &plan)?,
                    deletion: Some(plan),
                })
            }
            _ => Err(invalid()),
        }
    }
}
