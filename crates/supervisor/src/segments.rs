use std::collections::{BTreeMap, BTreeSet};

use ievolve_core::{AgentEvent, CheckResult, ModelRequest, RunError, Verdict};
use serde::{Deserialize, Serialize};

use crate::{Record, Session};

// Progress is branch-local. A new segment resets only the input measurement.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Progress {
    changed: BTreeSet<String>,
    pub(super) steps: Vec<String>,
    #[serde(default)]
    pub(super) plan: ievolve_core::PlanRevision,
    // Never seed another project with host evidence.
    #[serde(skip)]
    pub(super) proof: Option<crate::PlanEvidence>,
    pending_checks: BTreeMap<String, String>,
    pub(super) last_input: u64,
    #[serde(default)]
    pub(super) last_items: usize,
    #[serde(skip)]
    pub(super) tool_status: BTreeMap<String, bool>,
}

impl Progress {
    pub(super) fn observe(&mut self, event: &AgentEvent) {
        match event {
            AgentEvent::Plan(steps) => {
                self.plan.revision = self.plan.revision.saturating_add(1);
                self.steps.clone_from(steps);
            }
            AgentEvent::PlanUpdated(plan) => {
                self.steps.clear();
                self.plan.clone_from(plan);
            }
            AgentEvent::Checked(result) => self.check(result),
            AgentEvent::Summary {
                changed, checks, ..
            } => {
                self.changed.extend(changed.iter().cloned());
                for result in checks {
                    self.check(result);
                }
            }
            AgentEvent::ToolFinished { id, ok } => {
                self.tool_status.insert(id.clone(), *ok);
            }
            AgentEvent::Usage { tokens, .. } => self.last_input = tokens.input,
            _ => {}
        }
    }

    pub(super) fn check(&mut self, result: &CheckResult) {
        let name = &result.check.requirement;
        let command = &result.check.command;
        if result.verdict != Verdict::Passed {
            self.pending_checks.insert(name.clone(), command.clone());
        } else if self
            .pending_checks
            .get(name)
            .is_none_or(|prior| prior == command)
        {
            self.pending_checks.remove(name);
        }
    }

    pub(super) fn remove_checks(&mut self, removed: &[String]) {
        for name in removed {
            self.pending_checks.remove(name);
        }
    }
}

impl Session {
    /// Commit a sanitized request and its readable local summary atomically.
    /// Only a later transport attempt adds a body to the wire history.
    pub fn start_segment(&mut self, request: &ModelRequest, summary: &str) -> Result<(), RunError> {
        self.append(Record::Segment {
            request: request.clone(),
            summary: summary.into(),
        })
    }

    pub fn changed_files(&self) -> Vec<String> {
        self.history.progress.changed.iter().cloned().collect()
    }

    pub fn unfinished(&self) -> Vec<String> {
        let progress = &self.history.progress;
        let mut tasks = progress.steps.clone();
        if !progress.plan.steps.is_empty() {
            for step in progress.projected().steps {
                if !matches!(
                    step.state,
                    ievolve_core::StepState::Verified | ievolve_core::StepState::Reported
                ) {
                    tasks.push(step.display());
                }
            }
        }
        for task in progress.pending_checks.keys() {
            if !tasks.contains(task) {
                tasks.push(task.clone());
            }
        }
        tasks
    }

    /// The actual host outcome for an unsubmitted tool result, if known.
    pub fn pending_tool_status(&self, id: &str) -> Option<bool> {
        self.history.progress.tool_status.get(id).copied()
    }

    pub fn last_input_tokens(&self) -> u64 {
        self.history.progress.last_input
    }

    /// Count only items from the last transport attempt, excluding later replies.
    pub fn last_input_items(&self) -> usize {
        self.history.progress.last_items
    }
}
