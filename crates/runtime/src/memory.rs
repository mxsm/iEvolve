//! Local controller operations. Model tools do not dispatch these commands.
pub(crate) mod check;
#[cfg(feature = "learning")]
mod proposals;
pub(crate) mod recall;
use crate::CloudAccess;
pub use check::MemoryCheck;
use ievolve_core::{CheckShell, RunError};
pub use ievolve_store::memory::Deletion;
use ievolve_store::memory::{Details, Draft, Entry, Kind, Proof, State, When};
use ievolve_store::{Store, StoreError, credentials::CredentialError};
use secrecy::SecretString;
use std::{collections::BTreeMap, path::Path};

#[derive(Debug, Default)]
pub struct MemoryView {
    pub lines: Vec<String>,
    pub deletion: Option<Deletion>,
    /// A command that waits for approval.
    pub check: Option<MemoryCheck>,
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
/// Change one detail. `none` clears it.
fn change(details: &mut Details, field: &str, value: &str) -> Result<()> {
    let value = value.trim();
    if value.is_empty() {
        return Err(invalid());
    }
    let given = (value != "none").then(|| value.to_owned());
    match field {
        "kind" => {
            let kind = given.map(serde_json::Value::from);
            details.kind = kind
                .map(serde_json::from_value::<Kind>)
                .transpose()
                .map_err(|_| invalid())?;
            if details.kind != Some(Kind::Todo) {
                details.when = None;
            }
        }
        "except" => details.exceptions = given,
        "until" => details.until = given,
        "when" => {
            let date = |s: &str| s.bytes().all(|b| b.is_ascii_digit() || b == b'-');
            details.when = given.map(|s| match date(&s) {
                true => When::Date(s),
                false => When::Path(s.replace('\\', "/")),
            });
            if details.when.is_some() {
                details.kind = Some(Kind::Todo);
            }
        }
        "check" => {
            details.check = match value.split_once(' ') {
                None if given.is_none() => None,
                Some(("file", path)) => Some(Proof::File(path.trim().replace('\\', "/"))),
                Some(("symbol", rest)) => {
                    let (name, path) = rest.trim().split_once(' ').ok_or_else(invalid)?;
                    Some(Proof::Symbol {
                        name: name.into(),
                        path: path.trim().replace('\\', "/"),
                    })
                }
                Some(("command", text)) => {
                    Some(Proof::command(CheckShell::native(), text.trim().into()))
                }
                Some(("ask", text)) => Some(Proof::Question(text.trim().into())),
                _ => return Err(invalid()),
            }
        }
        _ => return Err(invalid()),
    }
    Ok(())
}

fn described(proof: &Proof) -> Result<String> {
    Ok(match proof {
        Proof::File(path) => format!("file {}", json(path)?),
        Proof::Symbol { name, path } => format!("symbol {} in {}", json(name)?, json(path)?),
        Proof::Command(command) => format!("command (posix-sh) {}", json(command)?),
        Proof::PowerShell(command) => format!("command (powershell) {}", json(command)?),
        Proof::Question(text) => format!("ask {}", json(text)?),
    })
}

/// What a session tells the user about a to-do.
pub(crate) fn reminder(entry: &Entry) -> Result<String> {
    let when = match &entry.details.when {
        Some(When::Date(date)) => format!(" due {date}"),
        Some(When::Path(path)) => format!(" for {path}"),
        None => String::new(),
    };
    let (id, text) = (entry.id, json(&entry.draft.text)?);
    Ok(format!(
        "To-do #{id}{when}: {text}. Use /memory done {id} when it is finished."
    ))
}

/// An entry as reference data for a model.
pub(crate) fn reference(entry: &Entry) -> serde_json::Value {
    let (draft, details) = (&entry.draft, &entry.details);
    let mut data = serde_json::json!({
        "id": entry.id, "source": entry.source, "known": entry.known,
        "topic": draft.topic, "scope": draft.scope, "text": draft.text
    });
    if let Some(kind) = details.kind {
        data["kind"] = serde_json::json!(kind);
    }
    if let Some(text) = &details.exceptions {
        data["exceptions"] = text.as_str().into();
    }
    match &details.when {
        Some(When::Date(date)) => data["due"] = date.as_str().into(),
        Some(When::Path(path)) => data["for"] = path.as_str().into(),
        None => {}
    }
    if let Some(state) = entry.state {
        let state = match state {
            State::Expired => "expired",
            State::Gone | State::Failed => "needs checking",
        };
        data["state"] = format!("{state}, not a current fact").into();
    }
    data
}

/// Rules that only some entries need.
pub(crate) fn reading_rules(entries: &[Entry]) -> &'static str {
    let exceptions = entries.iter().any(|e| e.details.exceptions.is_some());
    let todo = entries.iter().any(|e| e.details.kind == Some(Kind::Todo));
    match (exceptions, todo) {
        (false, false) => "",
        (true, false) => " An entry does not apply where one of its exceptions holds.",
        (false, true) => " An entry of kind todo is a reminder. Start it only if the user asks.",
        (true, true) => {
            " An entry does not apply where one of its exceptions holds. An entry of kind todo is a reminder. Start it only if the user asks."
        }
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
            ..Self::default()
        }
    }
    fn show(store: &Store, entry: &Entry) -> Result<Self> {
        let title = &entry.draft;
        let pin = if entry.pinned { " · pinned" } else { "" };
        let replaces = entry
            .replaces
            .map(|id| format!(" · replaces #{id}"))
            .unwrap_or_default();
        let state = match entry.state {
            None => "",
            Some(State::Expired) => " · expired",
            Some(State::Gone | State::Failed) => " · needs checking",
        };
        let mut result = Self::line(format!(
            "#{} · {} · {}{}{} · {} · {}{}",
            entry.id,
            json(&title.topic)?,
            entry.status,
            state,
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
        result.lines.push(format!("Known  {}", entry.known));
        result.details(entry)?;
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

    fn details(&mut self, entry: &Entry) -> Result<()> {
        let (id, details) = (entry.id, &entry.details);
        let mut line = |text: String| self.lines.push(text);
        if let Some(kind) = details.kind {
            line(format!("Kind  {}", json(&kind)?.trim_matches('"')));
        }
        if let Some(text) = &details.exceptions {
            line(format!("Exceptions  {}", json(text)?));
        }
        match &details.when {
            Some(When::Date(date)) => line(format!("When  {date}")),
            Some(When::Path(path)) => line(format!("When  {} comes up", json(path)?)),
            None => {}
        }
        if let Some(date) = &details.until {
            line(format!("Valid until  {date}"));
        }
        if let Some(proof) = &details.check {
            line(format!("Check  {}", described(proof)?));
        }
        match entry.state {
            Some(State::Expired) => line(format!(
                "This entry has expired. If it still applies, use /memory set {id} until with a later date or none."
            )),
            Some(State::Gone) => line(format!(
                "The file or symbol in the check is gone. If the entry still applies, use /memory set {id} check with another check or none."
            )),
            Some(State::Failed) => line(format!(
                "The command in the check failed. Use /memory check {id} to run it again, or /memory confirm {id} if the entry still applies."
            )),
            None => {}
        }
        Ok(())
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

    pub(crate) fn memory_key(&self, store: &Store) -> Result<SecretString> {
        if store.sharing_enabled().map_err(store_error)? {
            match self.credentials.redaction_key() {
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
        #[cfg(feature = "learning")]
        if matches!(
            parts.as_slice(),
            [
                "candidates"
                    | "confirm-proposal"
                    | "edit-proposal"
                    | "ignore-proposal"
                    | "undo-batch",
                ..
            ]
        ) {
            return proposals::command(self, &store, &parts);
        }
        check::recheck(p, &store, &store.entries().map_err(store_error)?)?;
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
            ["show", n] => {
                let entry = find(&store, id(n)?)?;
                let view = MemoryView::show(&store, &entry)?;
                #[cfg(feature = "learning")]
                {
                    let linked = store.memory_links(entry.id).map_err(store_error)?;
                    if !linked.is_empty() {
                        let mut view = view;
                        view.lines.push(format!("Linked entries {linked:?}"));
                        return Ok(view);
                    }
                }
                Ok(view)
            }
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
            ["done", n] => {
                let item = id(n)?;
                store.finish_todo(item).map_err(store_error)?;
                MemoryView::show(&store, &find(&store, item)?)
            }
            ["check", n] => {
                let entry = find(&store, id(n)?)?;
                let mut view = MemoryView::show(&store, &entry)?;
                match entry.details.check {
                    Some(proof @ (Proof::Command(_) | Proof::PowerShell(_))) => {
                        let (shell, command) = proof.as_command().ok_or_else(invalid)?;
                        if shell == CheckShell::native() && entry.status != "retired" {
                            view.check = Some(MemoryCheck::new(self, p, entry.id, command, shell)?);
                        } else if shell != CheckShell::native() {
                            view.lines.push(format!(
                                "shell_mismatch. This check needs {}. Review a {} command and set it with /memory set {} check command before running it.",
                                shell.name(), CheckShell::native().name(), entry.id
                            ));
                        }
                    }
                    Some(Proof::Question(_)) => view.lines.push(format!(
                        "If the answer is yes, use /memory confirm {0}. Otherwise correct or delete the entry.",
                        entry.id
                    )),
                    Some(_) if entry.state != Some(State::Gone) => {
                        view.lines.push("The file or symbol in the check exists.".into());
                    }
                    Some(_) => {}
                    None => view.lines.push(format!(
                        "This entry has no check. Set one with /memory set {} check.",
                        entry.id
                    )),
                }
                Ok(view)
            }
            ["set", n, rest] => {
                let entry = find(&store, id(n)?)?;
                let (field, value) = rest.trim().split_once(' ').ok_or_else(invalid)?;
                let mut details = entry.details.clone();
                change(&mut details, field, value)?;
                if let Some(proof) = details.check.as_ref().filter(|_| field == "check") {
                    check::validate(p, proof)?;
                }
                let next = store
                    .set_details(entry.id, details, &self.memory_key(&store)?)
                    .map_err(store_error)?;
                MemoryView::show(&store, &find(&store, next)?)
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
                    check: None,
                })
            }
            _ => Err(invalid()),
        }
    }
}
