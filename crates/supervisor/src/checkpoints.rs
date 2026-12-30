use std::{
    collections::{BTreeSet, HashSet},
    path::Path,
};

use ievolve_core::{Effect, ModelRequest, RunError, ToolCall};
use ievolve_store::credentials::Credentials;
use serde::{Deserialize, Serialize};

use crate::{History, Plan, Record, Session, checks::Checks, failed, segments::Progress};

#[cfg(feature = "learning")]
mod task;
#[cfg(feature = "learning")]
pub use task::VerifiedTask;

// Inherit one conversation prefix, never another project's journal or snapshot IDs.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Seed {
    request: Option<ModelRequest>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    files_only: bool,
    #[serde(default)]
    selection: Option<(String, String)>,
    #[serde(default)]
    progress: Progress,
    plan: Plan,
    checks: Checks,
    refusals: Vec<Effect>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    declined: Vec<Effect>,
    uncertain: Vec<ToolCall>,
    call_ids: HashSet<String>,
    #[serde(default)]
    unverified_proposals: BTreeSet<String>,
    had_background: bool,
}

impl Seed {
    pub(super) fn request(&self) -> Option<&ModelRequest> {
        self.request.as_ref()
    }
}

struct Checkpoint {
    snapshot: String,
    request: Option<ModelRequest>,
    progress: Progress,
    plan: Plan,
    awaiting_reply: bool,
    unverified_proposals: BTreeSet<String>,
}

#[derive(Default)]
pub(super) struct Timeline {
    messages: Vec<Checkpoint>,
    barrier: usize,
    pub(super) latest: Option<String>,
}

pub(super) fn validate_id(value: &str) -> Result<(), RunError> {
    if value.len() != 40
        || !value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(failed());
    }
    Ok(())
}

impl History {
    pub(super) fn current_message(&self) -> Option<usize> {
        self.current_snapshots()
            .map(|_| self.timeline.messages.len())
    }

    pub(super) fn current_snapshots(&self) -> Option<(String, String)> {
        self.target(self.timeline.messages.len()).ok()
    }

    /// The messages that undo can go back to.
    pub(super) fn undoable(&self) -> std::ops::RangeInclusive<usize> {
        let last = self.timeline.messages.len();
        if self.target(last).is_ok() {
            self.timeline.barrier + 1..=last
        } else {
            std::ops::RangeInclusive::new(1, 0)
        }
    }

    /// Compare the first message with the present. If something else changed
    /// the files in between, start after that and return true as well.
    pub(super) fn session_snapshots(&self) -> (Option<(String, String)>, bool) {
        let barrier = self.timeline.barrier;
        (self.target(barrier + 1).ok(), barrier > 0)
    }

    // A supplemental check can fail after a read, before any file changes.
    #[cfg(feature = "learning")]
    pub(super) fn owns_pack_snapshot(&self, message: usize, snapshot: &str) -> bool {
        message == self.timeline.messages.len()
            && self
                .target(message)
                .is_ok_and(|(_, after)| after == snapshot)
    }

    pub(super) fn owns_task_snapshot(&self, message: usize, snapshot: &str) -> bool {
        message == self.timeline.messages.len()
            && self
                .target(message)
                .is_ok_and(|(before, after)| before != after && after == snapshot)
    }

    // Explicit removals apply to the entire session, including branches
    // restored from older checkpoints. Leave the audit records untouched.
    pub(super) fn remove_check_tasks(&mut self, removed: &[String]) {
        if !removed.is_empty() {
            self.progress.remove_checks(removed);
            for checkpoint in &mut self.timeline.messages {
                checkpoint.progress.remove_checks(removed);
            }
        }
    }

    fn fork_point(&self, message: usize) -> Result<&Checkpoint, RunError> {
        self.require_checked()?;
        message
            .checked_sub(1)
            .and_then(|index| self.timeline.messages.get(index))
            .ok_or_else(|| RunError {
                code: "invalid_message".into(),
            })
    }

    pub(super) fn inherit(&mut self, seed: Seed) {
        self.request = seed.request;
        self.files_only |= seed.files_only;
        self.selection = seed.selection;
        self.progress = seed.progress;
        self.invalidate_plan_evidence();
        self.plan = seed.plan;
        self.checks = seed.checks;
        self.refusals = seed.refusals;
        self.declined = seed.declined;
        self.uncertain = seed.uncertain;
        self.call_ids = seed.call_ids;
        self.unverified_proposals = seed.unverified_proposals;
        self.had_background = seed.had_background;
    }

    pub(super) fn target(&self, message: usize) -> Result<(String, String), RunError> {
        self.require_checked()?;
        let index = message.checked_sub(1).ok_or_else(failed)?;
        let checkpoint = self.timeline.messages.get(index).ok_or_else(failed)?;
        if index < self.timeline.barrier {
            return Err(RunError {
                code: "workspace_changed".into(),
            });
        }
        let latest = self.timeline.latest.clone().ok_or_else(failed)?;
        Ok((checkpoint.snapshot.clone(), latest))
    }

    pub(super) fn checkpoint(&mut self, snapshot: String) {
        // An unexpected change between messages may belong to the user.
        if self
            .timeline
            .latest
            .as_ref()
            .is_some_and(|id| id != &snapshot)
        {
            self.diverged();
        }
        self.timeline.latest = Some(snapshot.clone());
        self.timeline.messages.push(Checkpoint {
            snapshot,
            request: self.request.clone(),
            progress: self.progress.clone(),
            plan: self.plan.clone(),
            awaiting_reply: self.awaiting_reply,
            unverified_proposals: self.unverified_proposals.clone(),
        });
    }

    pub(super) fn diverged(&mut self) {
        self.timeline.barrier = self.timeline.messages.len();
        self.invalidate_plan_evidence();
        self.timeline.latest = None;
    }

    pub(super) fn snapshot_taken(&mut self, snapshot: String) {
        if self.timeline.latest.as_ref() != Some(&snapshot) {
            self.invalidate_plan_evidence();
        }
        self.timeline.latest = Some(snapshot);
    }

    pub(super) fn rewind(&mut self, message: usize) -> Result<(), RunError> {
        // The target was validated before committing the rewind. Only branch
        // state changes. Refusals, used call IDs and the audit log survive.
        self.timeline.messages.truncate(message);
        let checkpoint = self.timeline.messages.pop().ok_or_else(failed)?;
        self.timeline.latest = Some(checkpoint.snapshot);
        self.request = checkpoint.request;
        let next = self.progress.plan.revision.saturating_add(1);
        self.progress = checkpoint.progress;
        self.progress.plan.revision = next;
        self.proposal_revision = self.proposal_revision.saturating_add(1);
        self.invalidate_plan_evidence();
        self.plan = checkpoint.plan;
        self.awaiting_reply = checkpoint.awaiting_reply;
        self.unverified_proposals = checkpoint.unverified_proposals;
        Ok(())
    }
}

impl Session {
    /// A divergence blocks undo, but does not change an immutable snapshot.
    pub fn fork_snapshot(&self, message: usize) -> Result<&str, RunError> {
        Ok(&self.history.fork_point(message)?.snapshot)
    }

    /// A result that the model has not seen would be lost in a copy.
    pub fn check_latest(&self) -> Result<(), RunError> {
        self.history.require_checked()?;
        if self.history.timeline.messages.is_empty() || !self.history.unreported.is_empty() {
            return Err(RunError {
                code: "invalid_message".into(),
            });
        }
        Ok(())
    }

    /// Start a fresh encrypted journal. Later refusals and checks still apply.
    /// Any plan in progress needs fresh approval in the new project.
    pub fn fork_to(
        &self,
        message: usize,
        root: &Path,
        vault: &dyn Credentials,
    ) -> Result<Self, RunError> {
        self.copy_to(Some(message), root, vault)
    }

    /// Without a message, continue from the end of the conversation.
    pub fn copy_to(
        &self,
        message: Option<usize>,
        root: &Path,
        vault: &dyn Credentials,
    ) -> Result<Self, RunError> {
        let state = &self.history;
        let (request, progress, plan, unverified_proposals) = match message {
            Some(message) => {
                let point = state.fork_point(message)?;
                (
                    &point.request,
                    &point.progress,
                    &point.plan,
                    &point.unverified_proposals,
                )
            }
            None => {
                self.check_latest()?;
                (
                    &state.request,
                    &state.progress,
                    &state.plan,
                    &state.unverified_proposals,
                )
            }
        };
        let plan = match plan {
            Plan::Inactive if self.in_plan() => Plan::Drafting,
            other => other.clone(),
        };
        let seed = Seed {
            request: request.clone(),
            files_only: state.files_only,
            selection: self.history.selection.clone(),
            progress: progress.clone(),
            plan,
            checks: self.history.checks.clone(),
            refusals: self.history.refusals.clone(),
            declined: self.history.declined.clone(),
            uncertain: self.history.uncertain.clone(),
            call_ids: self.history.call_ids.clone(),
            unverified_proposals: unverified_proposals.clone(),
            had_background: self.history.had_background,
        };
        let mut child = Self::open(root, vault, None)?;
        child.append(Record::Forked(Box::new(seed)))?;
        Ok(child)
    }

    /// Record the state before a user message. Message numbers start at one.
    pub fn checkpoint(&mut self, snapshot: &str) -> Result<usize, RunError> {
        self.append(Record::Checkpoint {
            snapshot: snapshot.into(),
            goal: None,
        })?;
        Ok(self.history.timeline.messages.len())
    }

    pub fn latest_snapshot(&self) -> Option<&str> {
        self.history.timeline.latest.as_deref()
    }

    /// The last task boundary before this outstanding delegated edit. A fork
    /// may have inherited the obligation without a usable local checkpoint.
    pub fn proposal_checkpoint(&self, path: &str) -> Option<&str> {
        let history = &self.history;
        if !history.unverified_proposals.contains(path) {
            return None;
        }
        history
            .timeline
            .messages
            .iter()
            .rev()
            .find(|point| !point.unverified_proposals.contains(path))
            .map(|point| point.snapshot.as_str())
    }

    /// May be recorded before an operation's result. This does not settle
    /// the pending intent or authorize an automatic retry.
    pub fn snapshot_taken(&mut self, snapshot: &str) -> Result<(), RunError> {
        self.append(Record::SnapshotTaken {
            snapshot: snapshot.into(),
        })
    }

    /// Block undo across a change not attributable to this session.
    pub fn diverged(&mut self) -> Result<(), RunError> {
        self.append(Record::Diverged)
    }

    /// Return the restore target and the expected workspace before undo.
    pub fn undo_target(&self, message: usize) -> Result<(String, String), RunError> {
        self.history.target(message)
    }

    /// Commit only after restoring the workspace successfully.
    pub fn rewind(&mut self, message: usize) -> Result<(), RunError> {
        self.append(Record::Rewind { message })
    }
}
