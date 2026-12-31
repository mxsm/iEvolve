//! Stable pages from one authenticated session and its immutable snapshots.
use super::{
    DiffLine, DiffSign, FileData, FileSummary, FileVersion, LogLine, Page, Sequence,
    lines::terminal_lines,
};
use crate::{CloudAccess, Update, changes::Files, fork::permitted_with_key};
use ievolve_core::{AgentEvent, RunError, Verdict};
use ievolve_store::{
    Store,
    credentials::{CredentialError, Credentials},
    redact::redact,
};
use ievolve_supervisor::{Session, Transcript};
use ievolve_workspace::{Snapshot, Workspace};
use secrecy::SecretString;
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

const PAGE_LIMIT: u32 = 512;
mod panel;

fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}

fn diff_error<T>(_: T) -> RunError {
    error("diff_unavailable")
}

fn count(value: usize) -> Result<u32, RunError> {
    u32::try_from(value).map_err(|_| error("output_too_large"))
}

fn range(offset: u32, limit: u32) -> Result<(usize, usize), RunError> {
    if !(1..=PAGE_LIMIT).contains(&limit) {
        return Err(error("invalid_page"));
    }
    Ok((offset as usize, limit as usize))
}

/// Hold one journal prefix for the duration of a view. No controller, open
/// database, workspace lock or provider key is retained by the reader.
pub struct SessionPages {
    project: PathBuf,
    root: PathBuf,
    id: String,
    vault: Arc<dyn Credentials>,
    pub(super) transcript: Transcript,
    sequence: Sequence,
}

impl CloudAccess {
    /// Call on a blocking worker and replace the view as a unit on refresh.
    pub fn session_pages(&self, project: &Path, id: &str) -> Result<SessionPages, RunError> {
        let project = project
            .canonicalize()
            .map_err(|_| error("project_missing"))?;
        let root = self
            .consent
            .state_root(&project, false)
            .map_err(|_| error("session_missing"))?;
        let transcript = Session::transcript(&root, &*self.credentials, id)?;
        let last = transcript.events.last().map_or(0, |entry| entry.0);
        Ok(SessionPages {
            project,
            root,
            id: id.into(),
            vault: self.credentials.clone(),
            transcript,
            sequence: Sequence::try_from(last).map_err(error)?,
        })
    }
}

impl SessionPages {
    pub(super) fn pending(&self) -> Result<(Vec<crate::Submission>, Option<String>), RunError> {
        self.read(|key| {
            let (mut entries, token) = Store::pending_snapshot(&self.root, &*self.vault, &self.id)
                .map_err(|_| error("queue_unavailable"))?;
            for entry in &mut entries {
                entry.text = redact(&entry.text, key);
            }
            Ok((entries, token))
        })
    }

    /// Replay only public display events. Reapply masking with the current
    /// credential before combining deltas from the stored journal.
    pub(super) fn conversation(&self) -> Result<Vec<super::SessionItem>, RunError> {
        use super::{SessionItem, StepIcon};
        self.read(|key| {
            let mut feed = crate::interface::Feed::new(key.clone());
            let mut items = Vec::new();
            let mut writing = false;
            let mut checkpoints = std::collections::BTreeMap::new();
            let mut start = 0;
            let mut inputs = self.transcript.inputs.iter().peekable();
            for (sequence, event) in &self.transcript.events {
                while let Some((_, input)) = inputs.next_if(|(after, _)| after < sequence) {
                    start = items.len();
                    items.push(SessionItem::User {
                        text: redact(&input.text, key),
                        quote: None,
                    });
                    writing = false;
                }
                if self.transcript.agent.is_some()
                    && let Some(step) = crate::agents::progress::ProgressLine::from_event(event)
                {
                    items.push(SessionItem::Progress {
                        seq: Sequence::try_from(*sequence).map_err(error)?,
                        step,
                    });
                    writing = false;
                    continue;
                }
                match event {
                    AgentEvent::Session { .. } => {
                        // Older terminal journals may have no display input.
                        start = items.len()
                            - usize::from(matches!(items.last(), Some(SessionItem::User { .. })));
                        writing = false;
                        continue;
                    }
                    AgentEvent::Checkpoint { message } => {
                        checkpoints.insert(*message, start);
                        writing = false;
                        continue;
                    }
                    AgentEvent::Rewound { message } => {
                        if let Some(index) = checkpoints.get(message) {
                            items.truncate(*index);
                        }
                        checkpoints.retain(|n, _| n < message);
                        writing = false;
                        continue;
                    }
                    AgentEvent::Text(_)
                    | AgentEvent::Notice(_)
                    | AgentEvent::ToolStarted { .. }
                    | AgentEvent::Discarded
                    | AgentEvent::Question { .. } => {}
                    AgentEvent::Thinking(_) => continue,
                    _ => {
                        writing = false;
                        continue;
                    }
                }
                match feed.mask(event.clone())? {
                    AgentEvent::Text(text) => {
                        if writing
                            && let Some(SessionItem::Text { text: current }) = items.last_mut()
                        {
                            current.push_str(&text);
                        } else {
                            items.push(SessionItem::Text { text });
                        }
                        writing = true;
                        continue;
                    }
                    AgentEvent::Discarded if writing => {
                        items.pop();
                    }
                    AgentEvent::ToolStarted { name, .. } => items.push(SessionItem::Step {
                        icon: StepIcon::Eye,
                        open: match name.as_str() {
                            "shell" | "process" | "run_check" => Some("term".into()),
                            "edit" | "write" => Some("diff".into()),
                            _ => None,
                        },
                        text: name,
                        add: None,
                        del: None,
                        tail: None,
                        detail: None,
                    }),
                    AgentEvent::Notice(text) => items.push(SessionItem::Earlier { text }),
                    AgentEvent::Question { question, .. } => {
                        items.push(SessionItem::Text { text: question })
                    }
                    _ => {}
                }
                writing = false;
            }
            items.extend(inputs.map(|(_, input)| SessionItem::User {
                text: redact(&input.text, key),
                quote: None,
            }));
            Ok(items)
        })
    }

    pub fn sequence(&self) -> Sequence {
        self.sequence
    }

    fn visible(&self) -> Result<(), RunError> {
        if Store::listed_sessions(&self.root)
            .map_err(|e| match e {
                ievolve_store::StoreError::Busy => error("session_busy"),
                _ => error("session_failed"),
            })?
            .iter()
            .any(|s| s.id == self.id)
        {
            Ok(())
        } else {
            Err(error("session_missing"))
        }
    }

    fn read<T>(
        &self,
        load: impl FnOnce(&SecretString) -> Result<T, RunError>,
    ) -> Result<T, RunError> {
        // A still-open view can outlive session erasure, an evaluation
        // reservation or a credential change. Recheck before returning data.
        self.visible()?;
        let key = match self.vault.redaction_key() {
            Ok(key) => key,
            Err(CredentialError::Missing) => "".into(),
            Err(_) => return Err(error("credential_unavailable")),
        };
        let result = load(&key)?;
        self.visible()?;
        Ok(result)
    }

    fn comparison(&self) -> Result<Option<(Workspace, Snapshot, Snapshot)>, RunError> {
        let Some((a, b)) = &self.transcript.snapshots else {
            return Ok(None);
        };
        if a == b {
            return Ok(None);
        }
        let workspace = Workspace::open_existing(&self.project, &Files::shadow(&self.root)?)
            .map_err(diff_error)?;
        Ok(Some((
            workspace,
            a.parse().map_err(diff_error)?,
            b.parse().map_err(diff_error)?,
        )))
    }

    pub(super) fn revision(&self, path: &str) -> Result<String, RunError> {
        let bytes = serde_json::to_vec(&(
            &self.id,
            &self.transcript.snapshots,
            &self.transcript.checks,
            path,
        ))
        .map_err(diff_error)?;
        Ok(hex::encode(Sha256::digest(bytes)))
    }

    pub(super) fn reviewed(
        &self,
        file: u32,
        token: &str,
    ) -> Result<Option<(u32, String)>, RunError> {
        let Some((index, Some(summary))) = self
            .files()?
            .into_iter()
            .enumerate()
            .filter(|(_, item)| item.is_some())
            .nth(file as usize)
        else {
            return Ok(None);
        };
        if summary.token.as_deref() != Some(token) {
            return Ok(None);
        }
        Ok(Some((count(index)?, summary.data.dir + &summary.data.name)))
    }

    /// Compare all messages of the session instead of the last one. Also return
    /// whether changes from elsewhere hide the earlier messages.
    pub fn whole_session(mut self) -> (Self, bool) {
        let (snapshots, partial) = self.transcript.session.clone();
        self.transcript.snapshots = snapshots;
        (self, partial)
    }

    /// Keep a slot for files whose contents or names cannot safely be shown.
    /// Omitting those slots would redirect later file indices.
    pub fn files(&self) -> Result<Vec<Option<FileSummary>>, RunError> {
        self.read(|key| {
            let Some((workspace, a, b)) = self.comparison()? else {
                return Ok(vec![]);
            };
            let suggested = suggestions(&self.transcript);
            workspace
                .diff(a, b)
                .map_err(diff_error)?
                .into_iter()
                .map(|change| {
                    let page =
                        match workspace.patch_page(a, b, &change.path, 0, 0, |path, bytes| {
                            permitted_with_key(path, bytes, key)
                        }) {
                            Ok(page) => page,
                            Err(ievolve_workspace::Error::Rejected) => return Ok(None),
                            Err(e) => return Err(diff_error(e)),
                        };
                    let path = change
                        .path
                        .to_str()
                        .ok_or_else(|| error("diff_unavailable"))?
                        .replace('\\', "/");
                    let (dir, name) = path.split_at(path.rfind('/').map_or(0, |i| i + 1));
                    let revision = self.revision(&path)?;
                    let edited = self.transcript.mappings.get(&revision);
                    let criterion = edited
                        .copied()
                        .unwrap_or_else(|| suggested.get(&path).copied());
                    let why = criterion
                        .and_then(|n| self.transcript.checks.get(n as usize))
                        .map(|check| redact(&check.requirement, key))
                        .unwrap_or_default();
                    let token = hex::encode(Sha256::digest(format!(
                        "{revision}:{criterion:?}:{}",
                        edited.is_some()
                    )));
                    Ok(Some(FileSummary {
                        count: count(page.total)?,
                        token: Some(token),
                        criterion,
                        edited: Some(edited.is_some()),
                        data: FileData {
                            dir: dir.into(),
                            name: name.into(),
                            why,
                            add: count(page.added)?,
                            del: count(page.removed)?,
                        },
                    }))
                })
                .collect()
        })
    }

    pub fn diff(&self, file: u32, offset: u32, limit: u32) -> Result<Page<DiffLine>, RunError> {
        self.file_page(file, offset, limit, None)
    }

    pub(super) fn file_page(
        &self,
        file: u32,
        offset: u32,
        limit: u32,
        source: Option<FileVersion>,
    ) -> Result<Page<DiffLine>, RunError> {
        let (start, size) = range(offset, limit)?;
        self.read(|key| {
            let (workspace, a, b) = self.comparison()?.ok_or_else(|| error("invalid_page"))?;
            let files = workspace.diff(a, b).map_err(diff_error)?;
            let file = files
                .get(file as usize)
                .ok_or_else(|| error("invalid_page"))?;
            if let Some(side) = source {
                let (version, other) = match side {
                    FileVersion::Before => (a, b),
                    FileVersion::After => (b, a),
                };
                let (total, lines) = workspace
                    .source_page(version, other, &file.path, start, size, |path, bytes| {
                        permitted_with_key(path, bytes, key)
                    })
                    .map_err(diff_error)?;
                let rows = lines
                    .into_iter()
                    .enumerate()
                    .map(|(i, text)| {
                        Ok(DiffLine {
                            n: Some(count(start + i + 1)?),
                            sign: DiffSign::Context,
                            text,
                            note: None,
                        })
                    })
                    .collect::<Result<_, RunError>>()?;
                return Ok(Page {
                    rows,
                    offset,
                    total: count(total)?,
                });
            }
            let page = workspace
                .patch_page(a, b, &file.path, start, size, |path, bytes| {
                    permitted_with_key(path, bytes, key)
                })
                .map_err(diff_error)?;
            let rows = page
                .rows
                .into_iter()
                .map(|row| DiffLine {
                    n: row.n,
                    sign: match row.sign {
                        '+' => DiffSign::Added,
                        '-' => DiffSign::Removed,
                        _ => DiffSign::Context,
                    },
                    text: row.text,
                    note: None,
                })
                .collect();
            Ok(Page {
                rows,
                offset,
                total: count(page.total)?,
            })
        })
    }

    pub fn output(&self, offset: u32, limit: u32) -> Result<Page<String>, RunError> {
        let (start, size) = range(offset, limit)?;
        self.read(|key| {
            let mut page = terminal_lines(&self.transcript.output, start, size)?;
            // Control codes may have split an otherwise recognizable token.
            for line in &mut page.rows {
                *line = redact(line, key);
            }
            Ok(page)
        })
    }

    pub fn log(&self, offset: u32, limit: u32) -> Result<Page<LogLine>, RunError> {
        let (start, size) = range(offset, limit)?;
        self.read(|key| {
            let events = &self.transcript.events;
            let mut rows = Vec::new();
            // A credential imported after recording can span deltas on
            // different pages. Replay both channel tails up to this page.
            let mut feed = crate::interface::Feed::new(key.clone());
            for (index, (sequence, event)) in
                events.iter().enumerate().take(start.saturating_add(size))
            {
                let event = match event {
                    AgentEvent::Text(_) | AgentEvent::Thinking(_) => feed.mask(event.clone())?,
                    _ if index < start => continue,
                    _ => event.clone(),
                };
                if index < start {
                    continue;
                }
                let failed = match &event {
                    AgentEvent::ToolFinished { ok, .. } => !*ok,
                    AgentEvent::Checked(check) => check.verdict == Verdict::Failed,
                    AgentEvent::Summary { verdict, .. } => *verdict == Verdict::Failed,
                    _ => false,
                };
                let wire = serde_json::to_string(&Update {
                    sequence: *sequence,
                    event,
                })
                .map_err(|_| error("session_failed"))?;
                rows.push(LogLine {
                    at: sequence.to_string(),
                    text: redact(&wire, key),
                    bad: failed.then_some(true),
                });
            }
            Ok(Page {
                rows,
                offset,
                total: count(events.len())?,
            })
        })
    }
}

/// Accept annotations only from a completed attempt with the current checks.
/// A path is matched to an already visible file. Never open a suggested path.
fn suggestions(transcript: &Transcript) -> std::collections::HashMap<String, u32> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Annotation {
        changed_file: String,
        requirement: u32,
    }
    let mut items = std::collections::HashMap::new();
    let mut reply = String::new();
    let mut active = false;
    for (_, event) in &transcript.events {
        match event {
            AgentEvent::Session { .. } | AgentEvent::Rewound { .. } | AgentEvent::Acceptance(_) => {
                items.clear();
                reply.clear();
                active =
                    matches!(event,AgentEvent::Acceptance(checks) if checks==&transcript.checks);
            }
            AgentEvent::Discarded | AgentEvent::ToolStarted { .. } => reply.clear(),
            AgentEvent::Text(s) if active => reply.push_str(s),
            AgentEvent::Summary { .. } if active => {
                active = false;
                for line in reply.lines() {
                    if let Ok(note) = serde_json::from_str::<Annotation>(line)
                        && let Some(index) = note.requirement.checked_sub(1)
                        && (index as usize) < transcript.checks.len()
                    {
                        items.insert(note.changed_file, index);
                    }
                }
            }
            _ => {}
        }
    }
    items
}

#[cfg(test)]
mod tests;
