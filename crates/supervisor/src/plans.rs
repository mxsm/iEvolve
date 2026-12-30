//! Plans are progress reports. Only the host journal supplies check evidence.
use crate::{History, Record, Session, checkpoints::validate_id, failed, segments::Progress};
use ievolve_core::{Check, CheckResult, PlanRevision, PlanStep, RunError, StepState, Verdict};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanEvidence {
    pub revision: u64,
    pub snapshot: String,
    pub baseline: String,
    pub inputs_sha256: String,
    pub requirement_ids: BTreeSet<String>,
}

#[derive(Serialize)]
pub struct Requirement {
    pub id: String,
    pub title: String,
}

#[derive(Serialize)]
pub struct PlanStatus {
    #[serde(flatten)]
    pub plan: PlanRevision,
    pub requirements: Vec<Requirement>,
    pub evidence: Option<PlanEvidence>,
}

fn invalid() -> RunError {
    RunError {
        code: "invalid_plan".into(),
    }
}

// A new command for the same label gets a different ID. Only the label and
// opaque ID are exposed to discussion tools, never a command to execute.
fn requirement_id(check: &Check) -> Result<String, RunError> {
    let bytes = serde_json::to_vec(check).map_err(|_| failed())?;
    use std::fmt::Write;
    let mut id = String::from("r");
    for byte in &Sha256::digest(bytes)[..16] {
        write!(id, "{byte:02x}").map_err(|_| failed())?;
    }
    Ok(id)
}

fn step_id(revision: u64, index: usize) -> String {
    format!("s{revision}_{}", index + 1)
}

impl Progress {
    pub(super) fn projected(&self) -> PlanRevision {
        let mut plan = self.plan.clone();
        if plan.steps.is_empty() {
            plan.steps = self
                .steps
                .iter()
                .enumerate()
                .map(|(i, title)| PlanStep {
                    id: step_id(plan.revision, i),
                    title: title.clone(),
                    state: StepState::Pending,
                    requirement_ids: vec![],
                    references: vec![],
                })
                .collect();
        }
        if let Some(proof) = &self.proof {
            for step in &mut plan.steps {
                if step.state == StepState::AwaitingVerification
                    && proof.revision == plan.revision
                    && !step.requirement_ids.is_empty()
                    && step
                        .requirement_ids
                        .iter()
                        .all(|id| proof.requirement_ids.contains(id))
                {
                    step.state = StepState::Verified;
                }
            }
        }
        plan
    }

    pub(super) fn display_steps(&self) -> Vec<String> {
        if self.plan.steps.is_empty() {
            self.steps.clone()
        } else {
            self.projected().lines()
        }
    }
}

#[derive(Default)]
pub(super) struct Attempt {
    next: usize,
    dual: bool,
    proof: Option<PlanEvidence>,
}

impl History {
    pub(super) fn invalidate_plan_evidence(&mut self) {
        self.progress.proof = None;
        self.plan_attempt = Attempt::default();
    }

    pub(super) fn validate_plan(&self, plan: &PlanRevision) -> Result<(), RunError> {
        let prior = self.progress.projected();
        if prior.revision.checked_add(1) != Some(plan.revision) || !plan.valid_update() {
            return Err(invalid());
        }
        let requirements: BTreeSet<_> = self
            .checks
            .required
            .iter()
            .map(requirement_id)
            .collect::<Result<_, _>>()?;
        let mut seen = BTreeSet::new();
        for (index, step) in plan.steps.iter().enumerate() {
            let new = step.id == step_id(plan.revision, index);
            let mut linked = BTreeSet::new();
            if !(new || prior.steps.iter().any(|s| s.id == step.id))
                || !seen.insert(&step.id)
                || !step
                    .requirement_ids
                    .iter()
                    .all(|id| requirements.contains(id) && linked.insert(id))
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    /// Only CheckRecorded goes through here. Display events, model text and
    /// summaries never participate. A new attempt must start with check zero.
    pub(super) fn observe_receipt(&mut self, result: &CheckResult) {
        self.progress.proof = None;
        let required = &self.checks.required;
        if required.first() == Some(&result.check) {
            self.plan_attempt = Attempt::default();
        }
        let attempt = &mut self.plan_attempt;
        let Some(proof) = result.evidence.as_ref().filter(|proof| {
            required.get(attempt.next) == Some(&result.check)
                && self.timeline.latest.as_ref() == Some(&proof.snapshot)
                && validate_id(&proof.baseline).is_ok()
                && proof.inputs_sha256.len() == 64
                && proof
                    .inputs_sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
                && proof.verdict() == result.verdict
        }) else {
            *attempt = Attempt::default();
            return;
        };
        if attempt.next == 0 {
            attempt.dual = proof.original.is_some();
        }
        let batch = attempt.proof.get_or_insert_with(|| PlanEvidence {
            revision: self.progress.plan.revision,
            snapshot: proof.snapshot.clone(),
            baseline: proof.baseline.clone(),
            inputs_sha256: proof.inputs_sha256.clone(),
            requirement_ids: BTreeSet::new(),
        });
        if proof.original.is_some() != attempt.dual
            || proof.snapshot != batch.snapshot
            || proof.inputs_sha256 != batch.inputs_sha256
            || proof.baseline != batch.baseline
        {
            *attempt = Attempt::default();
            return;
        }
        if result.verdict == Verdict::Passed
            && let Ok(id) = requirement_id(&result.check)
        {
            batch.requirement_ids.insert(id);
        }
        attempt.next += 1;
    }

    pub(super) fn confirmation(&self) -> Option<&PlanEvidence> {
        let proof = self.plan_attempt.proof.as_ref()?;
        (self.plan_attempt.next == self.checks.required.len()
            && self.timeline.latest.as_ref() == Some(&proof.snapshot)
            && self.progress.plan.revision == proof.revision
            && self.progress.plan.steps.iter().any(|step| {
                step.state == StepState::AwaitingVerification
                    && step
                        .requirement_ids
                        .iter()
                        .all(|id| proof.requirement_ids.contains(id))
            }))
        .then_some(proof)
    }
}

impl Session {
    pub fn plan_status(&self) -> Result<PlanStatus, RunError> {
        let requirements = self
            .checks()
            .iter()
            .map(|check| {
                Ok(Requirement {
                    id: requirement_id(check)?,
                    title: check.requirement.clone(),
                })
            })
            .collect::<Result<_, RunError>>()?;
        Ok(PlanStatus {
            plan: self.history.progress.projected(),
            requirements,
            evidence: self.history.progress.proof.clone(),
        })
    }

    pub fn structured_plan(&self) -> bool {
        !self.history.progress.plan.steps.is_empty()
    }

    pub fn prepare_plan(&self, mut update: PlanRevision) -> Result<PlanRevision, RunError> {
        let prior = self.history.progress.projected();
        if update.revision != prior.revision {
            return Err(RunError {
                code: "plan_changed".into(),
            });
        }
        update.revision = update.revision.checked_add(1).ok_or_else(invalid)?;
        for (i, step) in update.steps.iter_mut().enumerate() {
            if step.id.is_empty() {
                step.id = step_id(update.revision, i);
            } else if !prior.steps.iter().any(|s| s.id == step.id) {
                return Err(invalid());
            }
        }
        self.history.validate_plan(&update)?;
        Ok(update)
    }

    /// Called only after the host's final file and tool revision check.
    pub fn confirm_plan_checks(&mut self, snapshot: &str) -> Result<(), RunError> {
        if let Some(proof) = self.history.confirmation() {
            if proof.snapshot != snapshot {
                return Err(RunError {
                    code: "workspace_changed".into(),
                });
            }
            self.append(Record::PlanChecked(proof.clone()))?;
        }
        Ok(())
    }
}
