//! Durable, single-controller model sessions.

mod checkpoints;
mod checks;
mod packs;
mod plans;
mod recovery;
mod segments;
mod toolset;
mod transcript;

#[cfg(feature = "learning")]
pub use checkpoints::VerifiedTask;
pub use checks::{
    MAX_CHECKS, MAX_COMMAND_BYTES, MAX_REQUIREMENT_BYTES, fresh_checks, valid_check, verdict,
};
#[cfg(feature = "learning")]
pub use packs::PackFailure;
pub use packs::PackPin;
pub use plans::{PlanEvidence, PlanStatus, Requirement};
pub use recovery::{FileState, ProposalChange, ProposalFile, PublicationIntent};
pub use transcript::{CommandStatus, Headline, Input, RecordedCommand, Transcript};

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::Path,
};

use ievolve_core::{
    AgentEvent, Check, CheckResult, Effect, Item, ItemKind, ModelRequest, RunError, ToolCall,
    ToolOutput,
};
use ievolve_store::{Controller, Store, StoreError, credentials::Credentials};
use serde::{Deserialize, Serialize};

/// A ceiling on what a controller may recall and pin on later turns.
/// These identifiers cannot authorize a memory or an approval on their own.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskScope {
    #[serde(default)]
    pub ask: bool,
    /// A sticky command restriction, including on non-desktop resume.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub files_only: bool,
    /// Exact local sources for the desktop view. This list grants no execution.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hook_checks: Vec<Check>,
    pub memory: Vec<i64>,
    pub packs: Vec<(String, u32, String, String)>,
}

// Keep the wire JSON as a string so that even its outer whitespace survives.
// The structured request retains raw items for continuing the conversation.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Record {
    Forked(Box<checkpoints::Seed>),
    DesktopScope(TaskScope),
    DesktopFailure(String),
    DesktopAgent {
        agent: String,
        receipt: Option<String>,
    },
    DisplayInput {
        text: String,
        // Set for a task that ran without the interface.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        command: bool,
        // Whether text in it was pasted. Older records do not say.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pasted: Option<bool>,
    },
    ChangeMapping {
        revision: String,
        criterion: Option<u32>,
    },
    Event {
        sequence: u64,
        event: AgentEvent,
        // Child receipts are billed here but describe a different request.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        child_usage: bool,
    },
    ModelSelected {
        model: String,
        effort: String,
    },
    Segment {
        request: ModelRequest,
        summary: String,
    },
    Sent {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        toolset: Option<toolset::Manifest>,
        request: ModelRequest,
        body: String,
    },
    Completed {
        items: Vec<Item>,
    },
    CommandStarted {
        call: ToolCall,
    },
    FileStarted {
        call: ToolCall,
        before: Option<[u8; 32]>,
        after: [u8; 32],
    },
    ProposalStarted {
        call: ToolCall,
        files: Vec<ProposalFile>,
    },
    PublicationStarted {
        batch: PublicationIntent,
    },
    FilePublished {
        id: String,
        index: usize,
    },
    PublicationReconciled {
        id: String,
        status: ievolve_core::Publication,
        result: ToolOutput,
    },
    CommandFinished {
        id: String,
        result: ToolOutput,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        published: Option<usize>,
    },
    CommandUncertain {
        id: String,
        result: ToolOutput,
    },
    RecoveryGuard {
        enabled: bool,
    },
    PacksPinned {
        pins: Vec<PackPin>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        approvals: BTreeMap<String, String>,
    },
    PacksSkipped,
    PackNote {
        note: String,
    },
    PackFailure {
        pack: String,
        tools: [u8; 32],
    },
    PacksFinished,
    ReadStarted {
        call: ToolCall,
    },
    ReadFinished {
        id: String,
        result: ToolOutput,
    },
    ChecksUpdated {
        add: Vec<Check>,
        remove: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_count: Option<usize>,
    },
    CheckRecorded {
        result: CheckResult,
    },
    PlanChecked(PlanEvidence),
    PlanStarted,
    PlanProposed {
        content: String,
    },
    PlanApproved {
        seen: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revision: Option<u64>,
    },
    /// The user chose to work without approving a plan.
    PlanLeft,
    Refused {
        effects: Vec<Effect>,
    },
    /// The user declined one action. Similar actions need a separate approval.
    Declined {
        effects: Vec<Effect>,
    },
    Checkpoint {
        snapshot: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        goal: Option<(i64, [u8; 32])>,
    },
    VerifiedTask {
        message: usize,
        snapshot: String,
    },
    SnapshotTaken {
        snapshot: String,
    },
    Diverged,
    Rewind {
        message: usize,
    },
}

enum Observation {
    Body(String),
    Event(u64, AgentEvent),
}

#[derive(Clone, Default, Serialize, Deserialize)]
enum Plan {
    #[default]
    Inactive,
    Drafting,
    Proposed(String),
}

impl Plan {
    fn pending(&self) -> Option<&str> {
        match self {
            Self::Proposed(content) => Some(content),
            Self::Inactive | Self::Drafting => None,
        }
    }
}

pub struct Session {
    id: String,
    controller: Controller,
    history: History,
}

#[derive(Default)]
struct History {
    files_only: bool,
    last_event: u64,
    children: BTreeMap<String, ievolve_core::ChildTask>,
    progress: segments::Progress,
    // Destination is a user preference, independent of rewindable context.
    selection: Option<(String, String)>,
    request: Option<ModelRequest>,
    awaiting_reply: bool,
    call_ids: HashSet<String>,
    pending: Option<recovery::Pending>,
    unverified_proposals: BTreeSet<String>,
    reads: Vec<ToolCall>,
    unreported: Vec<(ToolCall, ToolOutput)>,
    hooks_enabled: bool,
    guarded_recovery: bool,
    pack_pins: Option<Vec<PackPin>>,
    #[cfg(feature = "learning")]
    pack_task_sequence: u64,
    #[cfg(feature = "learning")]
    pack_approvals: BTreeMap<String, String>,
    #[cfg(feature = "learning")]
    pack_failure: Option<(String, [u8; 32])>,
    uncertain: Vec<ToolCall>,
    had_background: bool,
    plan: Plan,
    proposal_revision: u64,
    plan_attempt: plans::Attempt,
    refusals: Vec<Effect>,
    declined: Vec<Effect>,
    checks: checks::Checks,
    timeline: checkpoints::Timeline,
}

fn failed() -> RunError {
    RunError {
        code: "session_failed".into(),
    }
}

/// Drop effects that are already recorded. Return whether any are left.
fn keep_new(known: &[Effect], effects: &mut Vec<Effect>) -> bool {
    let mut new = Vec::new();
    for effect in effects.drain(..) {
        if !known.contains(&effect) && !new.contains(&effect) {
            new.push(effect);
        }
    }
    *effects = new;
    !effects.is_empty()
}

fn storage_error(error: StoreError) -> RunError {
    match error {
        StoreError::Busy => RunError {
            code: "session_busy".into(),
        },
        StoreError::Missing => RunError {
            code: "session_missing".into(),
        },
        _ => failed(),
    }
}

impl History {
    // Older journals can identify the destination through their authenticated request.
    // A newer explicit choice also covers sessions interrupted before the first send.
    fn selected(&self) -> Option<(String, String)> {
        self.selection.clone().or_else(|| {
            self.request
                .as_ref()
                .map(|r| (r.model.clone(), r.effort.clone()))
        })
    }

    fn next_sequence(&self) -> Result<u64, RunError> {
        self.last_event.checked_add(1).ok_or_else(failed)
    }

    fn require_checked(&self) -> Result<(), RunError> {
        if self.pending.is_some() || !self.reads.is_empty() {
            return Err(RunError {
                code: "command_check_required".into(),
            });
        }
        Ok(())
    }

    fn load(records: &[Vec<u8>], observe: impl FnMut(Observation)) -> Result<Self, RunError> {
        Self::replay(records, observe, |_, _| {})
    }

    fn replay(
        records: &[Vec<u8>],
        mut observe: impl FnMut(Observation),
        mut inspect: impl FnMut(&Self, &Record),
    ) -> Result<Self, RunError> {
        let mut state = Self::default();
        for (index, bytes) in records.iter().enumerate() {
            let record = serde_json::from_slice(bytes).map_err(|_| failed())?;
            if index != 0 && matches!(record, Record::Forked(_)) {
                return Err(failed());
            }
            inspect(&state, &record);
            if let Some(item) = state.apply(record, None)? {
                observe(item);
            }
        }
        Ok(state)
    }

    fn validate(&self, record: &Record) -> Result<(), RunError> {
        if !matches!(
            record,
            Record::Event { .. }
                | Record::ModelSelected { .. }
                | Record::CommandFinished { .. }
                | Record::PublicationStarted { .. }
                | Record::FilePublished { .. }
                | Record::PublicationReconciled { .. }
                | Record::CommandUncertain { .. }
                | Record::RecoveryGuard { .. }
                | Record::PackNote { .. }
                | Record::ReadStarted { .. }
                | Record::ReadFinished { .. }
                | Record::CheckRecorded { .. }
                | Record::PlanChecked(_)
                | Record::SnapshotTaken { .. }
                | Record::Diverged
                | Record::Refused { .. }
                | Record::Declined { .. }
        ) {
            self.require_checked()?;
        }
        match record {
            Record::Sent {
                request,
                toolset: Some(manifest),
                ..
            } if !manifest.matches(request) => Err(failed()),
            Record::Event { sequence, .. } if *sequence != self.next_sequence()? => Err(failed()),
            Record::Event {
                child_usage: true,
                event,
                ..
            } if !matches!(event, AgentEvent::Usage { .. }) => Err(failed()),
            Record::PacksPinned { pins, approvals }
                if self.pack_pins.is_some() || !packs::valid_pins(pins, approvals) =>
            {
                Err(failed())
            }
            Record::PackNote { note } if self.pack_pins.is_none() || !packs::valid_note(note) => {
                Err(failed())
            }
            Record::PackFailure { pack, .. }
                if self.checks.required.is_empty()
                    || self
                        .pack_pins
                        .as_ref()
                        .is_none_or(|pins| pins.iter().all(|p| p.id != *pack)) =>
            {
                Err(failed())
            }
            Record::PacksFinished | Record::VerifiedTask { .. } if self.pack_pins.is_none() => {
                Err(failed())
            }
            Record::VerifiedTask { message, snapshot }
                if !self.owns_task_snapshot(*message, snapshot) =>
            {
                Err(failed())
            }
            Record::ModelSelected { model, effort }
                if model.trim().is_empty() || effort.trim().is_empty() =>
            {
                Err(failed())
            }
            Record::Segment { request, summary }
                if summary.trim().is_empty() || !Self::paired(&request.items)? =>
            {
                Err(RunError {
                    code: "invalid_segment".into(),
                })
            }
            Record::Event {
                event: AgentEvent::PlanUpdated(plan),
                ..
            } => self.validate_plan(plan),
            Record::Event {
                event: AgentEvent::Plan(_),
                ..
            } if !self.progress.plan.steps.is_empty() => Err(failed()),
            Record::PlanChecked(proof) if self.confirmation() != Some(proof) => Err(failed()),
            Record::CheckRecorded { result } if !self.checks.required.contains(&result.check) => {
                Err(failed())
            }
            Record::SnapshotTaken { snapshot } | Record::Checkpoint { snapshot, .. } => {
                checkpoints::validate_id(snapshot)
            }
            Record::Rewind { message } => self.target(*message).map(|_| ()),
            Record::Refused { effects } | Record::Declined { effects } if effects.is_empty() => {
                Err(failed())
            }
            Record::PlanProposed { content }
                if matches!(self.plan, Plan::Inactive) || content.trim().is_empty() =>
            {
                Err(RunError {
                    code: "invalid_plan".into(),
                })
            }
            Record::PlanApproved { seen, revision }
                if self.plan.pending() != Some(seen.as_str())
                    || revision.is_some_and(|r| r != self.proposal_revision) =>
            {
                Err(RunError {
                    code: "plan_changed".into(),
                })
            }
            Record::CommandStarted { call } => self.validate_call(
                call,
                &[
                    "shell",
                    "process",
                    "edit",
                    "write",
                    "run_check",
                    "mcp_call",
                    "web_fetch",
                    "web_search",
                ],
            ),
            Record::FileStarted { call, .. } => self.validate_call(call, &["edit", "write"]),
            Record::ProposalStarted { call, files } => {
                self.validate_call(call, &["delegate_edit"])?;
                self.timeline.latest.as_ref().ok_or_else(failed)?;
                recovery::validate_proposal(files)
            }
            Record::ReadStarted { call } => {
                self.validate_call(call, &["read", "search", "read_range", "search_scope"])
            }
            Record::ReadFinished { id, .. } => self.read_index(id).map(|_| ()),
            Record::PublicationStarted { batch } => self.validate_batch(batch),
            Record::FilePublished { id, index } => self.validate_file(id, *index),
            Record::PublicationReconciled { id, status, result } => {
                self.validate_reconciliation(id, status, result)
            }
            Record::CommandFinished {
                published: None, ..
            }
            | Record::CommandUncertain { .. }
                if self.batch().is_some() =>
            {
                Err(failed())
            }
            Record::CommandFinished { id, .. } | Record::CommandUncertain { id, .. }
                if self.pending.as_ref().map(|p| &p.call.call_id) != Some(id) =>
            {
                Err(failed())
            }
            Record::CommandFinished {
                result,
                published: Some(count),
                ..
            } => self.validate_published(*count, result.ok),
            _ => Ok(()),
        }
    }

    // Live updates and recovery follow the same transitions. A failed
    // validation or journal sync must leave the in-memory history unchanged.
    fn apply(
        &mut self,
        mut record: Record,
        writer: Option<&mut Controller>,
    ) -> Result<Option<Observation>, RunError> {
        self.validate(&record)?;
        let mut next_checks = None;
        let extend = match &mut record {
            Record::FileStarted { call, .. } => {
                recovery::retain_path(call)?;
                false
            }
            Record::ProposalStarted { call, .. } => {
                // The task and the child's edits are not recovery evidence.
                call.arguments = serde_json::value::to_raw_value(&serde_json::json!({}))
                    .map_err(|_| failed())?;
                false
            }
            Record::ChecksUpdated { add, remove, .. } => {
                let next = self.checks.updated(add, remove)?;
                if next == self.checks {
                    return Ok(None);
                }
                next_checks = Some(next);
                false
            }
            Record::Completed { items } => self.can_extend(items)?,
            Record::Refused { effects } => {
                if !keep_new(&self.refusals, effects) {
                    return Ok(None);
                }
                false
            }
            Record::Declined { effects } => {
                if !keep_new(&self.declined, effects) {
                    return Ok(None);
                }
                false
            }
            _ => false,
        };
        if let Some(writer) = writer {
            let bytes = serde_json::to_vec(&record).map_err(|_| failed())?;
            writer.append(&bytes).map_err(storage_error)?;
        }
        // A failure is eligible only at the very end of a journal. Even
        // an interrupted next invocation consumes it with its first record.
        #[cfg(feature = "learning")]
        {
            self.pack_failure = None;
        }
        match record {
            Record::Forked(seed) => self.inherit(*seed),
            Record::DesktopScope(scope) => self.files_only |= scope.files_only,
            Record::DesktopFailure(_)
            | Record::DesktopAgent { .. }
            | Record::DisplayInput { .. }
            | Record::ChangeMapping { .. } => {}
            Record::Event {
                sequence,
                event,
                child_usage,
            } => {
                self.last_event = sequence;
                if let AgentEvent::Child(task) = &event {
                    if task.state == ievolve_core::ChildState::Running {
                        self.children.insert(task.child.clone(), task.clone());
                    } else {
                        self.children.remove(&task.child);
                    }
                }
                if matches!(event, AgentEvent::Plan(_) | AgentEvent::PlanUpdated(_)) {
                    self.invalidate_plan_evidence();
                    if self.plan.pending().is_some() {
                        self.plan = Plan::Drafting;
                    }
                }
                if !child_usage {
                    self.progress.observe(&event);
                }
                self.observe_verification(&event);
                return Ok(Some(Observation::Event(sequence, event)));
            }
            Record::ModelSelected { model, effort } => self.selection = Some((model, effort)),
            Record::PacksPinned {
                pins,
                #[cfg(feature = "learning")]
                approvals,
                ..
            } => {
                self.pack_pins = Some(pins);
                #[cfg(feature = "learning")]
                {
                    // Replay restores the original anchor even when a resume
                    // records another Session event and checkpoint.
                    self.pack_task_sequence = self.last_event;
                    self.pack_approvals = approvals;
                }
            }
            Record::PacksSkipped => self.pack_pins = Some(Vec::new()),
            Record::PackNote { .. } => {}
            #[cfg(feature = "learning")]
            Record::PackFailure { pack, tools } => self.pack_failure = Some((pack, tools)),
            #[cfg(not(feature = "learning"))]
            Record::PackFailure { .. } => {}
            Record::PacksFinished | Record::VerifiedTask { .. } => self.pack_pins = None,
            Record::Segment { request, .. } => {
                // A switch commits the selection and summary in one frame.
                // Plain compaction of a rewound request must not switch back.
                if self.request.as_ref().is_some_and(|prior| {
                    prior.model != request.model || prior.effort != request.effort
                }) {
                    self.selection = Some((request.model.clone(), request.effort.clone()));
                }
                self.request = Some(request);
                self.awaiting_reply = false;
                self.progress.last_input = 0;
                self.progress.last_items = 0;
            }
            Record::ChecksUpdated { remove, .. } => {
                self.checks = next_checks.ok_or_else(failed)?;
                self.remove_check_tasks(&remove);
                self.invalidate_plan_evidence();
            }
            Record::CheckRecorded { result } => {
                self.observe_receipt(&result);
                self.progress.check(&result);
            }
            Record::PlanChecked(proof) => {
                self.progress.proof = Some(proof);
                self.plan_attempt = plans::Attempt::default();
            }
            Record::Refused { effects } => self.refusals.extend(effects),
            Record::Declined { effects } => self.declined.extend(effects),
            Record::Checkpoint { snapshot, .. } => self.checkpoint(snapshot),
            Record::SnapshotTaken { snapshot } => self.snapshot_taken(snapshot),
            Record::Diverged => self.diverged(),
            Record::Rewind { message } => {
                self.rewind(message)?;
                self.pack_pins = None;
                self.unreported.clear();
                self.guarded_recovery = self.hooks_enabled;
            }
            Record::PlanStarted => {
                self.invalidate_plan_evidence();
                self.plan = Plan::Drafting;
            }
            Record::PlanProposed { content } => {
                self.proposal_revision = self.proposal_revision.saturating_add(1);
                self.plan = Plan::Proposed(content);
            }
            Record::PlanApproved { .. } | Record::PlanLeft => self.plan = Plan::Inactive,
            Record::Sent { request, body, .. } => {
                self.unreported.clear();
                self.guarded_recovery = self.hooks_enabled;
                self.progress.last_items = request.items.len();
                self.progress.tool_status.clear();
                self.request = Some(request);
                self.awaiting_reply = true;
                return Ok(Some(Observation::Body(body)));
            }
            Record::Completed { items } => {
                if extend {
                    self.request
                        .as_mut()
                        .ok_or_else(failed)?
                        .items
                        .extend(items);
                }
                self.awaiting_reply = false;
            }
            Record::CommandStarted { call } => self.start_command(call, recovery::Intent::Command),
            Record::FileStarted {
                call,
                before,
                after,
            } => {
                self.start_command(
                    call,
                    recovery::Intent::File(recovery::Digests { before, after }),
                );
            }
            Record::ProposalStarted { call, files } => {
                self.start_command(call, recovery::Intent::Proposal(files));
            }
            Record::PublicationStarted { batch } => self.start_publication(batch)?,
            Record::FilePublished { .. } => self.confirm_file()?,
            Record::PublicationReconciled { status, result, .. } => {
                self.settle_publication(status, result)?
            }
            Record::CommandFinished {
                result, published, ..
            } => self.finish_command(result, false, published)?,
            Record::CommandUncertain { result, .. } => self.finish_command(result, true, None)?,
            Record::RecoveryGuard { enabled } => {
                self.hooks_enabled = enabled;
                // Disabling hooks later cannot release previous unreviewed results.
                self.guarded_recovery |= enabled;
            }
            Record::ReadStarted { call } => {
                self.call_ids.insert(call.call_id.clone());
                self.reads.push(call);
            }
            Record::ReadFinished { id, result } => {
                let call = self.reads.remove(self.read_index(&id)?);
                self.unreported.push((call, result));
            }
        }
        Ok(None)
    }

    // If interrupted between a call and its results, fall back to the last
    // sent input. The next sent request will include the complete exchange.
    fn can_extend(&self, items: &[Item]) -> Result<bool, RunError> {
        if !self.awaiting_reply {
            return Err(failed());
        }
        Self::paired(items)
    }

    fn paired(items: &[Item]) -> Result<bool, RunError> {
        let mut pending = HashSet::new();
        for item in items {
            match item.kind().map_err(|_| failed())? {
                ItemKind::ToolCall { call_id, .. } => {
                    if !pending.insert(call_id) {
                        return Err(failed());
                    }
                }
                ItemKind::ToolResult { call_id } if !pending.remove(&call_id) => {
                    return Err(failed());
                }
                _ => {}
            }
        }
        Ok(pending.is_empty())
    }
}

impl Session {
    /// Use the project's private state directory. Only an absent ID creates a new session.
    pub fn open(root: &Path, vault: &dyn Credentials, id: Option<&str>) -> Result<Self, RunError> {
        if id.is_some() && !root.try_exists().map_err(|_| failed())? {
            return Err(storage_error(StoreError::Missing));
        }
        let store = Store::for_session(root, vault).map_err(storage_error)?;
        let id = match id {
            Some(id) => id.to_owned(),
            None => store.create_session().map_err(storage_error)?,
        };
        Self::attach(store, id)
    }

    /// The caller holds the short-lived project catalog lock. Record the
    /// parent's memory dependencies before releasing it to a sibling.
    pub fn child(store: Store, parent: &str) -> Result<Self, RunError> {
        let id = store.create_session().map_err(storage_error)?;
        store.inherit_memory(parent, &id).map_err(storage_error)?;
        Self::attach(store, id)
    }

    fn attach(store: Store, id: String) -> Result<Self, RunError> {
        let controller = store.control(&id).map_err(storage_error)?;
        let mut history = History::load(controller.records(), |_| {})?;
        // A prior controller may have stopped before the final revision check.
        // Only committed PlanChecked evidence survives a restart.
        history.plan_attempt = plans::Attempt::default();
        Ok(Self {
            id,
            controller,
            history,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Keep a redacted copy for local display only. Observers and model
    /// requests have their own formats and never consume these records.
    pub fn display_input(&mut self, text: String) -> Result<(), RunError> {
        self.append(Record::DisplayInput {
            text,
            command: false,
            pasted: None,
        })
    }

    /// Keep a message from the terminal, and whether text in it was pasted.
    pub fn typed_input(&mut self, text: String, pasted: bool) -> Result<(), RunError> {
        self.append(Record::DisplayInput {
            text,
            command: false,
            pasted: Some(pasted),
        })
    }

    /// Keep the same copy for a task that ran without the interface.
    pub fn command_input(&mut self, text: String) -> Result<(), RunError> {
        self.append(Record::DisplayInput {
            text,
            command: true,
            pasted: None,
        })
    }

    /// Never interpret user, provider or command text as instructions to a controller.
    pub fn desktop_failure(&mut self, code: &str) -> Result<(), RunError> {
        if code.is_empty()
            || code.len() > 64
            || !code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        {
            return Err(RunError {
                code: "invalid_failure".into(),
            });
        }
        self.append(Record::DesktopFailure(code.into()))?;
        self.record_event(&AgentEvent::Notice(format!("Task stopped ({code})")))?;
        Ok(())
    }

    pub fn files_only(&self) -> bool {
        self.history.files_only
    }

    pub fn desktop_scope(&mut self, scope: TaskScope) -> Result<(), RunError> {
        self.append(Record::DesktopScope(scope))
    }

    /// An external receipt is for display and recovery. It never grants
    /// control over an interactive native session.
    pub fn desktop_agent(&mut self, agent: &str, receipt: Option<String>) -> Result<(), RunError> {
        self.append(Record::DesktopAgent {
            agent: agent.into(),
            receipt,
        })
    }

    /// A local display override keyed by the compared snapshots and requirements.
    /// It cannot change a requirement, a model request or a verifier result.
    pub fn map_change(&mut self, revision: String, criterion: Option<u32>) -> Result<(), RunError> {
        self.append(Record::ChangeMapping {
            revision,
            criterion,
        })
    }

    /// A new controller can report unfinished readers, never adopt live work
    /// or recover a conclusion from the child journal.
    pub fn interrupted_children(&self) -> Vec<ievolve_core::ChildTask> {
        self.history
            .children
            .values()
            .cloned()
            .map(|mut task| {
                task.state = ievolve_core::ChildState::Interrupted;
                task
            })
            .collect()
    }

    /// Persist a sanitized event before publishing it. Sequence numbers start
    /// at one and remain part of the session's audit history after undo.
    pub fn record_event(&mut self, event: &AgentEvent) -> Result<u64, RunError> {
        self.append_event(event, false)
    }

    /// Charge the parent without changing its next compaction boundary.
    pub fn record_child_usage(&mut self, event: &AgentEvent) -> Result<u64, RunError> {
        self.append_event(event, true)
    }

    fn append_event(&mut self, event: &AgentEvent, child_usage: bool) -> Result<u64, RunError> {
        let sequence = self.history.next_sequence()?;
        self.append(Record::Event {
            sequence,
            event: event.clone(),
            child_usage,
        })?;
        Ok(sequence)
    }

    /// Read authenticated events strictly after the last delivered sequence.
    /// Zero starts at the beginning. A watcher never takes the controller lock.
    pub fn events(
        root: &Path,
        vault: &dyn Credentials,
        id: &str,
        after: u64,
    ) -> Result<Vec<(u64, AgentEvent)>, RunError> {
        let records = Store::observe(root, vault, id).map_err(storage_error)?;
        let mut events = Vec::new();
        let history = History::load(&records, |item| {
            if let Observation::Event(sequence, event) = item
                && sequence > after
            {
                events.push((sequence, event));
            }
        })?;
        if after > history.last_event {
            return Err(RunError {
                code: "invalid_cursor".into(),
            });
        }
        Ok(events)
    }

    fn append(&mut self, record: Record) -> Result<(), RunError> {
        self.history.apply(record, Some(&mut self.controller))?;
        Ok(())
    }

    /// Set before recovering pending calls, including after a change of settings.
    pub fn set_recovery_guard(&mut self, enabled: bool) -> Result<(), RunError> {
        if self.history.hooks_enabled == enabled {
            return Ok(());
        }
        self.append(Record::RecoveryGuard { enabled })
    }

    pub fn guarded_recovery(&self) -> bool {
        self.history.guarded_recovery
    }

    /// Commit each sanitized attempt before transport, including retries.
    /// The body must be the exact UTF-8 payload, without headers.
    pub fn sent(&mut self, request: &ModelRequest, body: &[u8]) -> Result<(), RunError> {
        let body = std::str::from_utf8(body).map_err(|_| failed())?.to_owned();
        self.append(Record::Sent {
            toolset: Some(toolset::Manifest::new(request)),
            request: request.clone(),
            body,
        })
    }

    /// Commit the final items as one record, excluding provisional deltas.
    pub fn completed(&mut self, items: &[Item]) -> Result<(), RunError> {
        self.append(Record::Completed {
            items: items.to_vec(),
        })
    }

    pub fn history(&self) -> Result<Option<ModelRequest>, RunError> {
        self.history.require_checked()?;
        Ok(self.history.request.clone())
    }

    /// Block these effects for the rest of the session. Record only a user's
    /// explicit refusal. A missing answer or a policy denial is not a user
    /// decision and must not call this method.
    pub fn refuse(&mut self, effects: &[Effect]) -> Result<(), RunError> {
        self.append(Record::Refused {
            effects: effects.to_vec(),
        })
    }

    /// The number of the last recorded event.
    pub fn last_sequence(&self) -> u64 {
        self.history.last_event
    }

    pub fn refusals(&self) -> &[Effect] {
        &self.history.refusals
    }

    /// Record that the user declined one action. Later actions with these
    /// effects stay possible, but each needs its own approval.
    pub fn decline(&mut self, effects: &[Effect]) -> Result<(), RunError> {
        self.append(Record::Declined {
            effects: effects.to_vec(),
        })
    }

    pub fn declined(&self) -> &[Effect] {
        &self.history.declined
    }

    /// Enter read-only planning before sending a request. Starting a revision
    /// invalidates the old proposal even if the new request is interrupted.
    pub fn start_plan(&mut self) -> Result<(), RunError> {
        self.append(Record::PlanStarted)
    }

    pub fn in_plan(&self) -> bool {
        !matches!(self.history.plan, Plan::Inactive)
    }

    /// Store the exact sanitized text presented for approval.
    pub fn propose_plan(&mut self, content: &str) -> Result<(), RunError> {
        self.append(Record::PlanProposed {
            content: content.into(),
        })
    }

    pub fn pending_plan(&self) -> Option<&str> {
        self.history.plan.pending()
    }

    /// Include the decision's identity in the text used by a pre-confirming
    /// terminal. Preserve the original prompt for legacy recorded sessions.
    pub fn proposal_display(&self) -> Option<String> {
        let text = self.pending_plan()?;
        Some(
            if self
                .history
                .request
                .as_ref()
                .is_some_and(|request| request.has_tool("plan_status"))
            {
                format!("Proposal {}\n{text}", self.proposal_revision())
            } else {
                text.to_owned()
            },
        )
    }

    pub fn proposal_revision(&self) -> u64 {
        self.history.proposal_revision
    }

    /// Consume one exact presentation, even when the same text was proposed twice.
    pub fn approve_plan_at(&mut self, seen: &str, revision: u64) -> Result<(), RunError> {
        self.append(Record::PlanApproved {
            seen: seen.into(),
            revision: Some(revision),
        })
    }

    /// Stop planning without approving anything.
    pub fn leave_plan(&mut self) -> Result<(), RunError> {
        self.append(Record::PlanLeft)
    }

    /// Commit the sanitized intent before dispatch. Do not execute on error.
    pub fn command_started(&mut self, call: &ToolCall) -> Result<(), RunError> {
        self.append(Record::CommandStarted { call: call.clone() })
    }

    /// Record the sanitized result for this call, including failed attempts.
    /// For a background launch, the result is its handle. A later process
    /// action such as shutdown gets its own intent and result.
    pub fn command_finished(&mut self, id: &str, result: &ToolOutput) -> Result<(), RunError> {
        self.append(Record::CommandFinished {
            id: id.into(),
            result: result.clone(),
            published: None,
        })
    }

    /// A pending intent after a restart needs verification before continuing.
    pub fn pending_command(&self) -> Option<&ToolCall> {
        self.history.pending.as_ref().map(|p| &p.call)
    }

    /// Persist a preference even before the first request. This neither sends
    /// a request nor settles work that still needs recovery.
    pub fn select_model(&mut self, model: &str, effort: &str) -> Result<(), RunError> {
        if self
            .history
            .selection
            .as_ref()
            .is_some_and(|(name, level)| name == model && level == effort)
        {
            return Ok(());
        }
        self.append(Record::ModelSelected {
            model: model.into(),
            effort: effort.into(),
        })
    }

    pub fn current_selection(&self) -> Option<(String, String)> {
        self.history.selected()
    }

    /// Includes a model change even if no request has been sent since the switch.
    pub fn selected(
        root: &Path,
        vault: &dyn Credentials,
        id: &str,
    ) -> Result<Option<(String, String)>, RunError> {
        let records = Store::observe(root, vault, id).map_err(storage_error)?;
        let history = History::load(&records, |_| {})?;
        Ok(history.selected())
    }

    /// Read the authenticated prefix without taking ownership of the session.
    pub fn observe(
        root: &Path,
        vault: &dyn Credentials,
        id: &str,
    ) -> Result<Vec<Vec<u8>>, RunError> {
        let records = Store::observe(root, vault, id).map_err(storage_error)?;
        let mut bodies = Vec::new();
        History::load(&records, |item| {
            if let Observation::Body(body) = item {
                bodies.push(body.into_bytes());
            }
        })?;
        Ok(bodies)
    }
}
