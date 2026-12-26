use ievolve_core::{ModelRequest, RunError};

use crate::{History, Plan, Record, Session, failed};

struct Checkpoint {
    snapshot: String,
    request: Option<ModelRequest>,
    plan: Plan,
    awaiting_reply: bool,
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
            plan: self.plan.clone(),
            awaiting_reply: self.awaiting_reply,
        });
    }

    pub(super) fn diverged(&mut self) {
        self.timeline.barrier = self.timeline.messages.len();
        self.timeline.latest = None;
    }

    pub(super) fn snapshot_taken(&mut self, snapshot: String) {
        self.timeline.latest = Some(snapshot);
    }

    pub(super) fn rewind(&mut self, message: usize) -> Result<(), RunError> {
        // The target was validated before committing the rewind. Only branch
        // state changes. Refusals, used call IDs and the audit log survive.
        self.timeline.messages.truncate(message);
        let checkpoint = self.timeline.messages.pop().ok_or_else(failed)?;
        self.timeline.latest = Some(checkpoint.snapshot);
        self.request = checkpoint.request;
        self.plan = checkpoint.plan;
        self.awaiting_reply = checkpoint.awaiting_reply;
        Ok(())
    }
}

impl Session {
    /// Record the state before a user message. Message numbers start at one.
    pub fn checkpoint(&mut self, snapshot: &str) -> Result<usize, RunError> {
        self.append(Record::Checkpoint {
            snapshot: snapshot.into(),
        })?;
        Ok(self.history.timeline.messages.len())
    }

    pub fn latest_snapshot(&self) -> Option<&str> {
        self.history.timeline.latest.as_deref()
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
