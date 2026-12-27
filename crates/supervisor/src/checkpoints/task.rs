//! Extract one successful task without exporting requests, replies or diagnostics.
use crate::{History, Record, Session, failed, storage_error, verdict};
use ievolve_core::{AgentEvent, Check, CheckResult, RunError, Verdict};
use ievolve_store::{Store, credentials::Credentials};
use sha2::{Digest, Sha256};
use std::path::Path;

pub struct VerifiedTask {
    pub before: String,
    pub after: String,
    pub goal_id: i64,
    pub goal_sha: [u8; 32],
    pub checks: Vec<Check>,
    pub changed: Vec<String>,
}

enum Stage {
    Checkpoint,
    Acceptance,
    Checking,
    Passed(Vec<String>),
}

struct Attempt {
    goal: (i64, [u8; 32]),
    stage: Stage,
    receipts: Vec<CheckResult>,
    awaiting_event: bool,
}

impl Attempt {
    // Follow the same ordering as independent verification. A repair starts
    // another complete suite, so earlier passes cannot fill missing receipts.
    fn observe(&mut self, message: usize, history: &History, record: &Record) -> bool {
        use AgentEvent::*;
        let required = &history.checks.required;
        match record {
            Record::Event {
                event: Checkpoint { message: n },
                ..
            } if *n == message && matches!(self.stage, Stage::Checkpoint) => {
                self.stage = Stage::Acceptance;
            }
            Record::Event {
                event: Acceptance(checks),
                ..
            } if matches!(self.stage, Stage::Acceptance) && checks == required => {
                self.stage = Stage::Checking;
            }
            Record::SnapshotTaken { snapshot }
                if matches!(self.stage, Stage::Checking)
                    && history.timeline.latest.as_ref() != Some(snapshot) =>
            {
                self.receipts.clear();
                self.awaiting_event = false;
            }
            Record::CheckRecorded { result }
                if matches!(self.stage, Stage::Checking) && !self.awaiting_event =>
            {
                if self.receipts.len() == required.len() {
                    self.receipts.clear();
                }
                if required.get(self.receipts.len()) != Some(&result.check) {
                    return false;
                }
                self.receipts.push(result.clone());
                self.awaiting_event = true;
            }
            Record::Event {
                event: Checked(result),
                ..
            } if self.awaiting_event && self.receipts.last() == Some(result) => {
                self.awaiting_event = false;
            }
            Record::Event {
                event:
                    Summary {
                        changed,
                        checks,
                        verdict: Verdict::Passed,
                    },
                ..
            } if matches!(self.stage, Stage::Checking)
                && !self.awaiting_event
                && *checks == self.receipts
                && verdict(required, checks) == Verdict::Passed
                && !changed.is_empty() =>
            {
                self.stage = Stage::Passed(changed.clone());
            }
            Record::Event {
                event: Usage { .. } | MemoryCited { .. },
                ..
            } => {}
            Record::Event {
                event:
                    Session { .. } | Checkpoint { .. } | Acceptance(_) | Checked(_) | Summary { .. },
                ..
            }
            | Record::CheckRecorded { .. }
            | Record::Diverged
            | Record::PacksFinished
            | Record::Rewind { .. } => return false,
            Record::ChecksUpdated { .. } if !matches!(self.stage, Stage::Acceptance) => {
                return false;
            }
            _ if matches!(self.stage, Stage::Passed(_)) => return false,
            _ => {}
        }
        true
    }
}

impl Session {
    /// Reference the opt-in input without extending the lifetime of its text.
    pub fn checkpoint_for_task(
        &mut self,
        snapshot: &str,
        evidence: i64,
        goal: &str,
    ) -> Result<usize, RunError> {
        self.append(Record::Checkpoint {
            snapshot: snapshot.into(),
            goal: Some((evidence, Sha256::digest(goal).into())),
        })?;
        Ok(self.history.timeline.messages.len())
    }

    /// End a successful run at the exact revision independently checked.
    /// A divergence prevents export but does not change the task's verdict.
    pub fn finish_verified_task(&mut self, message: usize, snapshot: &str) -> Result<(), RunError> {
        if !self.history.owns_task_snapshot(message, snapshot) {
            return self.finish_packs();
        }
        self.append(Record::VerifiedTask {
            message,
            snapshot: snapshot.into(),
        })
    }

    /// Read the surviving branch of an authenticated journal. Never infer
    /// a task's endpoints from a later checkpoint or the current workspace.
    pub fn verified_task(
        root: &Path,
        vault: &dyn Credentials,
        id: &str,
        message: usize,
    ) -> Result<VerifiedTask, RunError> {
        let index = message.checked_sub(1).ok_or_else(failed)?;
        let records = Store::observe(root, vault, id).map_err(storage_error)?;
        let mut attempt = None;
        let mut selected = None;
        History::replay(
            &records,
            |_| {},
            |history, record| match record {
                Record::Checkpoint { goal, .. } => {
                    attempt = goal
                        .filter(|_| {
                            history.timeline.messages.len() == index
                                && history.unverified_proposals.is_empty()
                        })
                        .map(|goal| Attempt {
                            goal,
                            stage: Stage::Checkpoint,
                            receipts: vec![],
                            awaiting_event: false,
                        });
                }
                Record::Rewind { message: n } if *n <= message => {
                    attempt = None;
                    selected = None;
                }
                Record::VerifiedTask {
                    message: n,
                    snapshot,
                } => {
                    if let Some(Attempt {
                        stage: Stage::Passed(changed),
                        goal: (goal_id, goal_sha),
                        ..
                    }) = attempt.take()
                        && *n == message
                        && let Ok((before, _)) = history.target(message)
                    {
                        selected = Some(VerifiedTask {
                            before,
                            after: snapshot.clone(),
                            goal_id,
                            goal_sha,
                            checks: history.checks.required.clone(),
                            changed,
                        });
                    }
                }
                _ => {
                    if let Some(active) = &mut attempt
                        && !active.observe(message, history, record)
                    {
                        attempt = None;
                    }
                }
            },
        )?;
        selected.ok_or_else(failed)
    }
}
