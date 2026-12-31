//! Staged command changes and direct edits share the same publication boundary.
pub(crate) mod acceptance;
pub(crate) mod draft;
mod hooks;
#[cfg(feature = "learning")]
mod packs;
pub(crate) use hooks::hook_decision;
mod proposal;
pub(crate) mod publication;

use crate::{
    ApprovalReply, CloudAccess,
    approvals::Action,
    terminal::{Confirm, Gate, failure, stage, update},
};
use ievolve_authz::{Approval, Decision, Layer, Policy, decide};
use ievolve_core::{AgentEvent, Effect, RunError, ToolCall, ToolOutput};
use ievolve_store::redact::redact;
use ievolve_supervisor::Session;
use ievolve_tools::{Change, Editor, Terminal, TerminalAction};
use ievolve_workspace::{Snapshot, Workspace};
use secrecy::SecretString;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};
use std::{collections::BTreeSet, time::Instant};

type Result<T> = std::result::Result<T, RunError>;
type HookCopy = (Snapshot, Vec<(String, String)>);
fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}
fn unavailable<T>(_: T) -> RunError {
    error("workspace_unavailable")
}
fn invalid<T>(_: T) -> RunError {
    error("session_failed")
}

#[derive(Default, Debug)]
pub enum Writes {
    #[default]
    Disabled,
    Project {
        denied: Vec<PathBuf>,
    },
}

pub(crate) struct Files {
    // Serialize controllers of different sessions in this project, too.
    _lock: File,
    project: PathBuf,
    shadow: PathBuf,
}

impl Drop for Files {
    fn drop(&mut self) {
        // Release before closing, including when a child inherited the fd.
        let _ = self._lock.unlock();
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn workspace_release_with_duplicated_descriptor()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let state = dir.path().join("0".repeat(32));
    std::fs::create_dir(&state)?;
    let files = Files::open(dir.path(), &state)?;
    let _inherited = files._lock.try_clone()?;
    assert!(Files::open(dir.path(), &state).is_err());
    drop(files);
    Files::open(dir.path(), &state)?;
    Ok(())
}
impl Files {
    pub fn open(project: &Path, state: &Path) -> Result<Self> {
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(state.join("workspace.lock"))
            .map_err(unavailable)?;
        lock.try_lock().map_err(|_| error("workspace_busy"))?;
        Ok(Self {
            _lock: lock,
            project: project.to_owned(),
            shadow: Self::shadow(state)?,
        })
    }
    pub(crate) fn shadow(state: &Path) -> Result<PathBuf> {
        // libgit2 reserves space for long pack names on Windows. Use a
        // compact sibling below the validated projects directory. Workspace
        // verifies the full canonical project identity on every reopen.
        let parent = state.parent().ok_or_else(|| error("invalid_state"))?;
        let id = state
            .file_name()
            .and_then(|v| v.to_str())
            .and_then(|v| v.get(..32))
            .filter(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| error("invalid_state"))?;
        Ok(parent.join(format!("shadow-{id}")))
    }
    // The libgit2 index is local to the thread performing this operation.
    pub(crate) fn workspace(&self) -> Result<Workspace> {
        Workspace::open(&self.project, &self.shadow).map_err(unavailable)
    }
    pub fn start(&mut self, session: &mut Session, writes: &Writes) -> Result<usize> {
        let id = self.initial_snapshot(session, writes)?;
        session.checkpoint(&id)
    }

    #[cfg(feature = "learning")]
    pub fn start_with_goal(
        &mut self,
        session: &mut Session,
        writes: &Writes,
        goal: Option<(i64, &str)>,
    ) -> Result<usize> {
        let Some((evidence, text)) = goal else {
            return self.start(session, writes);
        };
        let id = self.initial_snapshot(session, writes)?;
        session.checkpoint_for_task(&id, evidence, text)
    }

    fn initial_snapshot(&self, session: &mut Session, writes: &Writes) -> Result<String> {
        if let Writes::Project { denied } = writes
            && !denied.is_empty()
        {
            let effects = denied
                .iter()
                .cloned()
                .map(Effect::Write)
                .collect::<Vec<_>>();
            session.refuse(&effects)?;
        }
        let id = self.workspace()?.snapshot().map_err(unavailable)?;
        Ok(id.to_string())
    }
}

impl CloudAccess {
    /// Local, explicit user action. Never dispatch a model request for undo.
    pub fn undo(&self, project: &Path, id: &str, message: usize) -> Result<()> {
        let state = self
            .consent
            .state_root(project, false)
            .map_err(|_| error("session_missing"))?;
        let _lease = self.control_for(&state, id)?;
        let mut session = Session::open(&state, &*self.credentials, Some(id))?;
        let (before, current) = session.undo_target(message)?;
        let files = Files::open(project, &state)?;
        let mut workspace = files.workspace()?;
        let before = before.parse().map_err(unavailable)?;
        let current = current.parse().map_err(unavailable)?;
        let paths = workspace
            .diff(before, current)
            .map_err(unavailable)?
            .iter()
            .map(|change| slashes(&change.path.to_string_lossy()))
            .collect::<Vec<_>>();
        workspace
            .undo(before, current)
            .map_err(|_| error("undo_conflict"))?;
        let restored = workspace.snapshot().map_err(unavailable)?;
        if !workspace.same_tree(before, restored).map_err(unavailable)? {
            return Err(error("undo_conflict"));
        }
        self.project_store(project)?
            .rewind_agent_files(id, message, &paths, &restored.to_string())
            .map_err(|_| error("project_store_unavailable"))?;
        session.rewind(message)?;
        session.snapshot_taken(&restored.to_string())?;
        session.record_event(&AgentEvent::Rewound { message })?;
        Ok(())
    }
}

/// Remember what the agent leaves in a file, to notice later edits.
pub(crate) struct Tracker {
    pub access: CloudAccess,
    pub message: usize,
}

impl Tracker {
    fn store(&self, project: &Path) -> Result<ievolve_store::Store> {
        self.access.project_store(project)
    }
}

/// Snapshots use one separator on every system.
pub(crate) fn slashes(path: &str) -> String {
    if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.into()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Review {
    Standard,
    // Only the built-in editor can request this path, for one exact preview.
    SingleTextEdit,
}

pub(crate) struct Changes {
    pub gate: Gate,
    tracker: Option<Tracker>,
    written: Mutex<BTreeMap<String, [u8; 32]>>,
    egress: Option<Arc<ievolve_store::consent::ConsentStore>>,
    project: PathBuf,
    publish: bool,
    interactive_edits: bool,
    model_shell: ievolve_core::CheckShell,
    reads: Mutex<Reads>,
    files: Mutex<Files>,
    pub deadline: Instant,
    /// The last copy made for a hook and the exact project version it shows.
    hook_copy: Mutex<Option<HookCopy>>,
    modified: Mutex<(usize, BTreeSet<String>)>,
    stopped: Mutex<Option<ievolve_core::Publication>>,
    delegated: Mutex<BTreeSet<String>>,
}

mod reads;
use reads::{Reads, comparison_key};

pub(crate) struct Replacement {
    path: String,
    before: Option<Vec<u8>>,
    after: Vec<u8>,
}
impl Replacement {
    pub(crate) fn preview(&self, key: &SecretString) -> Result<Option<crate::ReplacementPreview>> {
        let Ok(before) = self.before.as_deref().map(std::str::from_utf8).transpose() else {
            return Ok(None);
        };
        let Ok(after) = std::str::from_utf8(&self.after) else {
            return Ok(None);
        };
        // An escaped approval request may hide a token visible in the raw text.
        for text in [self.path.as_str(), before.unwrap_or_default(), after] {
            if redact(text, key) != text || text.contains("[REDACTED]") {
                return Err(error("sensitive_event"));
            }
        }
        Ok(Some(crate::ReplacementPreview {
            path: self.path.clone(),
            before: before.map(str::to_owned),
            after: after.to_owned(),
        }))
    }

    fn effects(&self) -> [Effect; 1] {
        [Effect::Write(self.path.clone().into())]
    }
    fn describe(&self) -> String {
        let prior = self.before.as_ref().map(|v| String::from_utf8_lossy(v));
        format!(
            "Replace {:?}\nBefore {prior:?}\nAfter {:?}",
            self.path,
            String::from_utf8_lossy(&self.after)
        )
    }
}

#[test]
fn replacement_previews_preserve_bytes_and_reject_sensitive_content() -> Result<()> {
    let key = "private\tcredential".into();
    let mut change = Replacement {
        path: "code".into(),
        before: None,
        after: "中文\ttext\r\nnext".as_bytes().to_vec(),
    };
    let preview = change
        .preview(&key)?
        .ok_or_else(|| error("missing_preview"))?;
    assert!(preview.before.is_none());
    assert_eq!(preview.after.as_bytes(), change.after);
    change.before = Some(Vec::new());
    let preview = change
        .preview(&key)?
        .ok_or_else(|| error("missing_preview"))?;
    assert_eq!(preview.before.as_deref(), Some(""));
    change.before = Some(b"private\tcredential".to_vec());
    assert!(change.preview(&key).is_err());
    change.before = Some(vec![255]);
    assert!(change.preview(&key)?.is_none());
    change.before = None;
    change.after = b"private\tcredential".to_vec();
    assert!(change.preview(&key).is_err());
    Ok(())
}

impl Changes {
    pub fn with_interactive_edits(mut self, user: Option<&dyn crate::User>) -> Self {
        // Only the trusted desktop controller sets this reviewed scope.
        // It grants no command, session approval or interactive setup rights.
        let desktop_review = self
            .gate
            .commands
            .control
            .context
            .as_ref()
            .is_some_and(|scope| scope.ask && scope.files_only);
        self.interactive_edits = user.is_some_and(|user| desktop_review || user.interactive());
        self
    }

    pub fn with_model_shell(mut self, shell: ievolve_core::CheckShell) -> Self {
        self.model_shell = shell;
        self
    }

    // Restored tool definitions are immutable. User checks have their own
    // interpreter and are verified independently of model tools.
    fn incompatible_shell(&self) -> Option<ToolOutput> {
        (self.model_shell != ievolve_core::CheckShell::native())
            .then(|| failure("shell_mismatch. Start a new session for commands on this platform."))
    }

    pub fn with_egress(mut self, store: Arc<ievolve_store::consent::ConsentStore>) -> Self {
        self.egress = Some(store);
        self
    }
    pub fn with_tracker(mut self, tracker: Option<Tracker>) -> Self {
        self.tracker = tracker;
        self
    }
    pub fn new(
        gate: Gate,
        project: &Path,
        files: Files,
        writes: &Writes,
        deadline: Instant,
    ) -> Result<Self> {
        let publish = matches!(writes, Writes::Project { .. }) && !gate.plan;
        let outstanding = gate
            .commands
            .log
            .session
            .lock()
            .map_err(invalid)?
            .unverified_proposal_paths();
        let this = Self {
            gate,
            tracker: None,
            written: Mutex::default(),
            egress: None,
            project: project.into(),
            publish,
            interactive_edits: false,
            model_shell: ievolve_core::CheckShell::native(),
            reads: Mutex::default(),
            files: Mutex::new(files),
            deadline,
            hook_copy: Mutex::default(),
            stopped: Mutex::default(),
            modified: Mutex::new((outstanding.len(), outstanding.iter().cloned().collect())),
            delegated: Mutex::new(
                outstanding
                    .iter()
                    .map(|name| comparison_key(name))
                    .collect(),
            ),
        };
        this.policy()?;
        Ok(this)
    }

    pub fn changed(&self) -> Result<(usize, Vec<String>)> {
        let state = self.modified.lock().map_err(unavailable)?;
        Ok((state.0, state.1.iter().cloned().collect()))
    }

    /// A write followed by a revert is absent from the final delta. Do not
    /// infer a misfire from an incomplete or diverged checkpoint.
    #[cfg(feature = "learning")]
    pub(crate) fn final_delta(&self, message: usize) -> Option<Vec<String>> {
        let (before, after) = self.session().ok()?.undo_target(message).ok()?;
        let workspace = self.files.lock().ok()?.workspace().ok()?;
        let changes = workspace
            .diff(before.parse().ok()?, after.parse().ok()?)
            .ok()?;
        changes
            .into_iter()
            .map(|c| c.path.to_str().map(slashes))
            .collect()
    }

    pub fn version(&self) -> Result<Snapshot> {
        self.files
            .lock()
            .map_err(unavailable)?
            .workspace()?
            .snapshot()
            .map_err(unavailable)
    }

    /// The same divergence and pending-operation barriers that protect undo
    /// also guard the two endpoints of this optional comparison.
    pub fn line_stats(
        &self,
        message: usize,
        verified: Snapshot,
        paths: Vec<String>,
    ) -> Option<Vec<crate::LineStats>> {
        let (before, after) = self.session().ok()?.undo_target(message).ok()?;
        if after.parse::<Snapshot>().ok()? != verified {
            return None;
        }
        let before = before.parse().ok()?;
        let workspace = self.files.lock().ok()?.workspace().ok()?;
        let stats = paths
            .into_iter()
            .filter_map(|path| {
                let (added, removed) = workspace
                    .line_stats(before, verified, Path::new(&path))
                    .ok()??;
                Some(crate::LineStats {
                    path,
                    added,
                    removed,
                })
            })
            .collect();
        Some(stats)
    }

    pub(super) fn delivered(
        &self,
        items: &[ievolve_core::Item],
    ) -> std::result::Result<(), ievolve_core::ModelError> {
        self.reads
            .lock()
            .map_err(|_| ievolve_core::ModelError::InvalidItem)?
            .delivered(items)
    }

    pub fn observer(self: &Arc<Self>) -> ievolve_tools::Observer {
        let owner = self.clone();
        Arc::new(move |read| {
            if let Ok(mut known) = owner.reads.lock() {
                known.observe(read);
            }
        })
    }
    fn session(&self) -> Result<MutexGuard<'_, Session>> {
        self.gate.commands.log.session.lock().map_err(invalid)
    }
    fn policy(&self) -> Result<Policy> {
        let scope = Layer::new(Decision::Deny)
            .with(Effect::Read(".".into()), Decision::Allow)
            .with(Effect::Write(".".into()), Decision::Allow)
            .with(Effect::Unknown, Decision::Allow);
        let mut policy =
            Policy::new(&self.project, scope.clone(), scope.clone(), scope).map_err(unavailable)?;
        for effect in self.session()?.refusals() {
            policy
                .refuse(effect.clone())
                .map_err(|_| error("invalid_refusal"))?;
        }
        Ok(policy)
    }
    fn allowed(&self, change: &Replacement, review: Review) -> Result<Decision> {
        if !self.publish
            || change
                .path
                .eq_ignore_ascii_case(crate::verification::CONFIG)
        {
            return Ok(Decision::Deny);
        }
        let policy = self.policy()?;
        let evaluation = policy.evaluate(&change.effects());
        if review == Review::SingleTextEdit {
            // Use the real mode. An uncertain automatic run cannot become
            // eligible just because another rule requires a fresh approval.
            return Ok(ievolve_authz::reviewed_edit(
                self.gate.mode,
                self.gate.plan,
                &evaluation,
            ));
        }
        let mode =
            if self.gate.mode == crate::PermissionMode::Auto && self.needs_new_approval(change)? {
                crate::PermissionMode::Ask
            } else {
                self.gate.mode
            };
        Ok(decide(
            mode,
            self.gate.plan,
            self.gate.commands_enabled(),
            &evaluation,
        ))
    }
    /// An uncertain command or an earlier refusal of this file requires an
    /// approval for each edit.
    fn needs_new_approval(&self, change: &Replacement) -> Result<bool> {
        let session = self.session()?;
        Ok(!session.uncertain_commands().is_empty()
            || change
                .effects()
                .iter()
                .any(|effect| session.declined().contains(effect)))
    }
    fn approve(&self, change: &Replacement, key: &SecretString, review: Review) -> Result<bool> {
        let description = change.describe();
        if redact(&description, key) != description || description.contains("[REDACTED]") {
            return Ok(false);
        }
        let effects = change.effects();
        match self.allowed(change, review)? {
            Decision::Deny => Ok(false),
            Decision::Allow => Ok(true),
            Decision::Ask => {
                let approvals = &self.gate.commands.control.approvals;
                let file = Action::Edit {
                    path: change.path.clone(),
                };
                let content = Action::Content {
                    path: change.path.clone(),
                    after: change.after.clone(),
                };
                if approvals.declined(&content) {
                    return Ok(false);
                }
                let offer = review == Review::Standard && !self.needs_new_approval(change)?;
                if offer && approvals.allows(&file) {
                    return Ok(true);
                }
                let preview = change.preview(key)?;
                if review == Review::SingleTextEdit && preview.is_none() {
                    return Ok(false);
                }
                let approval = Approval::new(&description, &effects, &change.after);
                let reply = self.gate.channel.approve_with(
                    AgentEvent::ApprovalRequested {
                        request: description,
                        effects: effects.to_vec(),
                    },
                    preview,
                    if review == Review::SingleTextEdit {
                        crate::interaction::ApprovalScope::FileOnly
                    } else {
                        crate::interaction::ApprovalScope::standard(offer)
                    },
                )?;
                if self.gate.commands.control.pause_pending() {
                    return Ok(false);
                }
                if let Some(ApprovalReply::Refuse(_)) = reply {
                    self.session()?.decline(&effects)?;
                    approvals.decline(content);
                }
                let Some(reply) = reply.filter(ApprovalReply::allows) else {
                    return Ok(false);
                };
                if !approval.matches(&change.describe(), &effects, &change.after) {
                    return Ok(false);
                }
                if offer && reply == ApprovalReply::Session {
                    approvals.allow(file);
                }
                Ok(true)
            }
        }
    }
    // The exact project state before a command must still be the state this
    // session owns. Preserve external edits, even when they have the same size.
    fn snapshot(&self, changes: &[Replacement]) -> Result<Snapshot> {
        let files = self.files.lock().map_err(unavailable)?;
        let mut ws = files.workspace()?;
        let now = ws.snapshot().map_err(unavailable)?;
        let mut session = self.session()?;
        if let Some(previous) = session.latest_snapshot() {
            let last: Snapshot = previous.parse().map_err(unavailable)?;
            if last != now {
                for delta in ws.diff(last, now).map_err(unavailable)? {
                    let matches = changes.iter().any(|c| {
                        Path::new(&c.path) == delta.path
                            && self
                                .gate
                                .commands
                                .root
                                .current(&c.path)
                                .is_ok_and(|v| v.as_ref() == Some(&c.after))
                    });
                    if !matches {
                        session.diverged()?;
                        break;
                    }
                }
            }
        }
        session.snapshot_taken(&now.to_string())?;
        Ok(now)
    }
    fn approve_batch(&self, changes: &[Replacement], key: &SecretString) -> Result<bool> {
        self.review_changes(changes, key, Review::Standard)
    }

    fn review_changes(
        &self,
        changes: &[Replacement],
        key: &SecretString,
        review: Review,
    ) -> Result<bool> {
        if review == Review::SingleTextEdit && (!self.interactive_edits || changes.len() != 1) {
            return Ok(false);
        }
        for change in changes {
            if self.gate.commands.control.cancelled()
                || self.gate.commands.control.pause_pending()
                || !self.approve(change, key, review)?
            {
                return Ok(false);
            }
        }
        // Check all destinations again after the last prompt, before writing any.
        for change in changes {
            if self.allowed(change, review)? == Decision::Deny
                || !self
                    .gate
                    .commands
                    .root
                    .current(&change.path)
                    .is_ok_and(|v| v == change.before)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn finish(
        &self,
        call: &ToolCall,
        output: ToolOutput,
        applied: &[Replacement],
    ) -> Result<ToolOutput> {
        self.snapshot(applied)?;
        let commands = &self.gate.commands;
        if !applied.is_empty()
            && let Ok(key) = commands.checked_key(call)
        {
            commands.files_written(&call.call_id, applied, &key);
        }
        let batch = {
            let session = self.session()?;
            session
                .pending_publication()
                .is_some()
                .then(|| session.pending_proposal().map_or(0, <[_]>::len))
        };
        if batch.is_some_and(|count| count != applied.len()) {
            // Only settle an exact, acknowledged prefix. This permits undo of
            // a known partial write. A conflict or a missing receipt still
            // requires recovery before the project can be touched again.
            let status = self.publication(&[])?;
            if status.conflicts.is_empty() && status.applied.len() == applied.len() {
                self.session()?
                    .reconcile_publication(&call.call_id, status.clone(), output)?;
                *self.stopped.lock().map_err(unavailable)? = Some(status);
            }
            self.track()?;
            return Err(error("publication_incomplete"));
        }
        if batch.is_some() || call.name == "delegate_edit" {
            self.session()?
                .proposal_finished(&call.call_id, &output, applied.len())?;
        } else {
            self.session()?.command_finished(&call.call_id, &output)?;
        }
        self.track()?;
        Ok(output)
    }
    /// Save the files written by the last call, even if it failed later.
    fn track(&self) -> Result<()> {
        let written = std::mem::take(&mut *self.written.lock().map_err(unavailable)?);
        let Some(tracker) = self.tracker.as_ref().filter(|_| !written.is_empty()) else {
            return Ok(());
        };
        let (id, sequence, snapshot) = {
            let session = self.session()?;
            let Some(snapshot) = session.latest_snapshot().map(str::to_owned) else {
                return Ok(());
            };
            (session.id().to_owned(), session.last_sequence(), snapshot)
        };
        let saved: Snapshot = snapshot.parse().map_err(unavailable)?;
        let workspace = self.files.lock().map_err(unavailable)?.workspace()?;
        // Someone may have changed a file again before the snapshot.
        let mut paths = vec![];
        for (path, digest) in written {
            let bytes = workspace
                .read(saved, Path::new(&path))
                .map_err(unavailable)?;
            if bytes.is_some_and(|b| <[u8; 32]>::from(Sha256::digest(b)) == digest) {
                paths.push(path);
            }
        }
        tracker
            .store(&self.project)?
            .save_agent_files(&id, tracker.message, sequence, &snapshot, &paths)
            .map_err(|_| error("project_store_unavailable"))
    }
    fn replacements(
        &self,
        changes: Vec<(String, String)>,
        original: &BTreeMap<String, String>,
        collect: bool,
        key: &SecretString,
    ) -> Result<Option<Vec<Replacement>>> {
        let mut replacements = Vec::new();
        for (path, text) in changes {
            let before = original.get(&path).map(|s| s.as_bytes().to_vec());
            if !collect
                || text.contains("[REDACTED]")
                || redact(&text, key) != text
                || text.contains("PRIVATE KEY-----")
                || text.len() > 1024 * 1024
                || text.contains('\0')
                || !self
                    .gate
                    .commands
                    .root
                    .current(&path)
                    .is_ok_and(|v| v == before)
                || !self
                    .reads
                    .lock()
                    .map_err(unavailable)?
                    .matches(&path, before.as_deref(), false)
            {
                return Ok(None);
            }
            replacements.push(Replacement {
                path,
                before,
                after: text.into_bytes(),
            });
        }
        Ok(Some(replacements))
    }
    pub fn command(&self, call: &ToolCall, command: &str, collect: bool) -> Result<ToolOutput> {
        self.command_in(call, command, collect, None)
    }
    fn command_in(
        &self,
        call: &ToolCall,
        command: &str,
        collect: bool,
        view: Option<acceptance::View<'_>>,
    ) -> Result<ToolOutput> {
        // The optional HTTP broker is only used by cooperating clients. It
        // requires approval for this command even in automatic mode.
        let proxy = crate::egress::Proxy::new(
            self.egress
                .as_deref()
                .filter(|_| self.publish && ievolve_commands::HAS_LINUX_BRIDGE),
            &self.project,
            &self.gate,
            self.deadline,
        )?;
        let mut scope = proxy.as_ref().map(|p| p.describe()).unwrap_or_default();
        if let Some(view) = &view {
            scope.push_str(view.label());
        }
        let confirm = if proxy.is_some() {
            Confirm::Always
        } else {
            crate::terminal::shell_confirmation(command)
        };
        if let Some(blocked) = self.gate.authorize_command(call, confirm, &scope)? {
            return Ok(blocked);
        }
        let commands = &self.gate.commands;
        let key = commands.checked_key(call)?;
        let mut staged = stage(&commands.root, &commands.policy, &key)?;
        let snapshot = self.snapshot(&[])?;
        if let Some(view) = view {
            self.validate_tools()?;
            staged = view.select(staged, snapshot)?;
        }
        let original = if collect {
            BTreeMap::from_iter(staged.iter().cloned())
        } else {
            BTreeMap::new()
        };
        if commands.control.pause_pending() {
            return Ok(ToolOutput::skipped_for_pause());
        }
        self.session()?.command_started(call)?;
        let started = commands.command_begins(&call.call_id, command, &key);
        let done = |output: ToolOutput, applied: &[Replacement]| {
            commands.command_ends(&call.call_id, &output, started, &key);
            self.finish(call, output, applied)
        };
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        let cancelled = || commands.control.cancelled();
        if commands.control.pause_pending() {
            return done(ToolOutput::skipped_for_pause(), &[]);
        }
        let result = if let Some(proxy) = proxy {
            ievolve_commands::run_proxied(
                staged,
                command,
                collect,
                remaining,
                &commands.tools,
                cancelled,
                &|url| proxy.fetch(url, &key),
            )
        } else {
            ievolve_commands::ProjectCommands::new(&self.project, &commands.tools)
                .run(staged, command, collect, remaining, cancelled)
        };
        if commands.control.cancelled() {
            done(failure("Command interrupted."), &[])?;
            return Err(error("interrupted"));
        }
        let Ok((result, changes)) = result else {
            return done(failure("The local process could not run the command."), &[]);
        };
        let unsupported = result.unsupported;
        let mut output = update(result, false);
        output.output = redact(&output.output, &key);
        // The command ran. Keep its result visible when no change is saved.
        let withheld = |reason: &str| failure(&format!("{reason}\n{}", output.output));
        if unsupported {
            return done(
                withheld(
                    "The command ran, but none of its file changes were saved. Only new or edited text files can be saved. Deleted, renamed, linked and binary files cannot. Command result",
                ),
                &[],
            );
        }
        let Some(replacements) = self.replacements(changes, &original, collect, &key)? else {
            return done(
                withheld(
                    "The command ran, but its file changes are unsupported or stale and none were saved. Read the files again. Command result",
                ),
                &[],
            );
        };
        if !self.approve_batch(&replacements, &key)? {
            if commands.control.pause_pending() {
                return done(
                    withheld("Paused after the command ran. No file changes saved. Command result"),
                    &[],
                );
            }
            let result = done(
                withheld(
                    "The command ran, but its file changes were refused or stale. Check the project before continuing. Command result",
                ),
                &[],
            )?;
            commands.ensure_running()?;
            return Ok(result);
        }
        let count = self.apply_approved(call, &replacements)?;
        if count < replacements.len() {
            return done(
                withheld("File publication stopped. Review the applied and pending files."),
                &replacements[..count],
            );
        }
        done(output, &replacements)
    }
}

impl Editor for Changes {
    fn perform(&self, call: &ToolCall, action: Change) -> Result<ToolOutput> {
        let name = match &action {
            Change::Check { command } => {
                if let Some(refused) = self.incompatible_shell() {
                    return Ok(refused);
                }
                return self.command(call, command, false);
            }
            Change::Edit { path, .. } | Change::Write { path, .. } => path.clone(),
        };
        let key = self.gate.commands.checked_key(call)?;
        if !self.publish {
            return Ok(failure("Workspace writes are disabled."));
        }
        let review = if self.gate.single_edit_only(self.interactive_edits) {
            Review::SingleTextEdit
        } else if self.gate.commands_enabled() {
            Review::Standard
        } else {
            return Ok(failure("Workspace writes are disabled."));
        };
        let Ok(current) = self.gate.commands.root.current(&name) else {
            return Ok(failure("File is unavailable for editing."));
        };
        if let Err(reason) =
            self.reads
                .lock()
                .map_err(unavailable)?
                .authorize(&name, current.as_deref(), &action)
        {
            return Ok(failure(reason));
        }
        let after = match action.replacement(current.as_deref()) {
            Ok(bytes) => bytes,
            Err(e) => {
                return Ok(failure(&format!(
                    "{}: read again and provide an exact, unique match.",
                    e.code
                )));
            }
        };
        if after.contains(&0) || redact(&String::from_utf8_lossy(&after), &key).as_bytes() != after
        {
            return Ok(failure("Sensitive content is not writable."));
        }
        let changes = [Replacement {
            path: name,
            before: current,
            after,
        }];
        self.snapshot(&[])?;
        self.session()?
            .file_started(call, changes[0].before.as_deref(), &changes[0].after)?;
        if !self.review_changes(&changes, &key, review)?
            || self.apply_approved(call, &changes)? != changes.len()
        {
            return self.finish(
                call,
                if self.gate.commands.control.pause_pending() {
                    ToolOutput::skipped_for_pause()
                } else {
                    failure("Write refused or stale. Read again before editing.")
                },
                &[],
            );
        }
        self.finish(
            call,
            ToolOutput {
                image: None,
                ok: true,
                output: "File updated.".into(),
            },
            &changes,
        )
    }
}

impl Terminal for Changes {
    fn perform(&self, call: &ToolCall, action: TerminalAction) -> Result<ToolOutput> {
        if let Some(refused) = self.incompatible_shell() {
            return Ok(refused);
        }
        if let TerminalAction::Shell {
            command,
            background: false,
        } = &action
            && (self.publish || self.gate.plan)
        {
            return self.command(call, command, self.publish);
        }
        let result = self.gate.perform(call, action);
        self.snapshot(&[])?;
        result
    }
}
