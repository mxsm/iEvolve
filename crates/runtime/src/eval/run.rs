//! Consent and durable scheduling for independent, native comparisons.
use super::*;
use crate::{Selection, pack::Version};
use ievolve_evolve::schedule::{Schedule, Slot};
use ievolve_store::{
    Store, StoreError,
    eval::runs::{self, Saved},
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

mod report;
#[cfg(test)]
pub(crate) use report::approval_fixture;
#[cfg(test)]
mod tests;
pub use report::{Behavior, Benefit, Category, Decision, Report};

const STALE: &str =
    "This evaluation changed or is no longer available. Check its version, tasks and project.";
const EXPIRED: &str = "The 72-hour evaluation window has closed.";
const UNAVAILABLE: &str = "Cannot allocate the evaluation. Check the task set and the three-use limit for this pack across versions.";
const REFUSED: &str = "Evaluation requires the project's current provider permission.";

fn time_left(created: i64, now: i64) -> Option<u64> {
    let elapsed = u64::try_from(now.checked_sub(created)?).ok()?;
    (72_u64 * 3600).checked_sub(elapsed).filter(|n| *n > 0)
}

pub(super) fn seconds(created: i64) -> Result<u64, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| EXPIRED)?
        .as_secs();
    time_left(created, i64::try_from(now).map_err(|_| EXPIRED)?).ok_or_else(|| EXPIRED.into())
}

fn store_error(error: StoreError) -> String {
    match error {
        StoreError::Busy => "Another process is using the project or evaluating a pack.",
        StoreError::InvalidEvaluation => UNAVAILABLE,
        _ => MISSING,
    }
    .into()
}

#[derive(Debug, PartialEq)]
pub enum RunRequest {
    New {
        arms: Vec<Arm>,
        selection: Selection,
        budget: u64,
    },
    Resume(i64),
    Latest,
}

/// Shared by the consent screen, the report and the approval review.
pub fn pairing_notice(pairs: &Pairing) -> String {
    let warning = if pairs.attainable {
        "Reaching the threshold is possible. This does not establish adequate power."
    } else {
        "Warning! Even winning every pair cannot reach the threshold."
    };
    format!(
        "D vs B across {} distinct tasks. Best possible one-sided p is {:?} if D wins every pair. Threshold {}. {warning}\n\
         Observed pairs {}. Missing or pending pairs {}. Non-ties {}. Ties do not contribute to the sign test.\n\
         The task set, arms and cost cap are fixed. The test requires all scheduled arms, even if early results look favorable. Retries replace attempts and never add pairs.",
        pairs.planned,
        pairs.best_p_value,
        pairs.threshold,
        pairs.observed,
        pairs.missing,
        pairs.non_ties
    )
}

#[derive(Debug, Serialize)]
pub struct RunPreview {
    pub pairs: Pairing,
    pub retry_attempts: usize,
    pub pack: String,
    pub version: u32,
    pub model: String,
    pub effort: String,
    pub arms: Vec<Arm>,
    pub runs: usize,
    pub per_run: u64,
    pub budget: u64,
    pub remaining: u64,
    pub upper_bound: u64,
    pub resume: Option<i64>,
    pub effect_claim: String,
}

pub struct Plan {
    slots: Vec<Slot>,
    #[cfg(test)]
    pub(crate) recordings: BTreeMap<(i64, Arm), PathBuf>,
    project: PathBuf,
    root: PathBuf,
    preview: RunPreview,
    batch: Batch,
    saved: Option<Saved>,
}

impl Plan {
    pub fn preview(&self) -> &RunPreview {
        &self.preview
    }

    #[cfg(test)]
    pub(crate) fn scheduled_slots(&self) -> &[Slot] {
        &self.slots
    }
}

#[derive(Serialize)]
pub struct RunSummary {
    pub pairs: Pairing,
    pub id: i64,
    pub created_at: i64,
    pub status: &'static str,
    pub pack: String,
    pub version: u32,
    pub model: String,
    pub effort: String,
    pub executor: String,
    pub arms: Vec<Arm>,
    pub budget: u64,
    pub remaining: u64,
    pub effect_claim: String,
    pub receipts: Vec<Receipt>,
}

// Never serialize this into a client response. Only encrypted project storage
// may retain memory references, even when the reference is still current.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Batch {
    pub(super) pack: String,
    pub(super) version: u32,
    pub(super) content_sha: String,
    pub(super) model: String,
    pub(super) effort: String,
    pub(super) executor: String,
    pub(super) schedule: Schedule,
    memories: BTreeMap<i64, memory::Frozen>,
    tools_hash: [u8; 32],
}

fn tools_hash(owner: &CloudAccess, project: &Path) -> Result<[u8; 32], String> {
    let tools = owner.command_tools(project).map_err(|_| MISSING)?;
    Ok(Sha256::digest(serde_json::to_vec(&tools).map_err(|_| MISSING)?).into())
}

impl Batch {
    fn encode(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec(self).map_err(|_| MISSING.into())
    }

    pub(super) fn decode(saved: &Saved, candidate: &Version) -> Result<Self, String> {
        let batch: Self = serde_json::from_slice(&saved.body).map_err(|_| STALE)?;
        if saved.pack != candidate.id
            || saved.version != candidate.version
            || saved.content_sha != candidate.content_sha
            || batch.pack != candidate.id
            || batch.version != candidate.version
            || batch.content_sha != candidate.content_sha
            || batch.executor != "native"
            || batch.schedule.tasks().len() != batch.memories.len()
            || batch
                .schedule
                .tasks()
                .iter()
                .any(|(id, _)| !batch.memories.contains_key(id))
            || batch.schedule.budget() > 1_000_000_000
        {
            return Err(STALE.into());
        }
        Ok(batch)
    }

    fn selection(&self) -> Result<Selection, String> {
        crate::select(&self.model, Some(&self.effort)).map_err(|_| STALE.into())
    }

    fn preview(&self, candidate: &Version, resume: Option<i64>, slots: &[Slot]) -> RunPreview {
        let runs = slots.len();
        let per_run = self.schedule.per_run();
        RunPreview {
            pairs: Pairing::for_schedule(&self.schedule),
            retry_attempts: slots
                .iter()
                .filter(|slot| self.schedule.is_retry(**slot))
                .count(),
            pack: self.pack.clone(),
            version: self.version,
            effect_claim: candidate.effect_claim.clone(),
            model: self.model.clone(),
            effort: self.effort.clone(),
            arms: self.schedule.arms().to_vec(),
            runs,
            per_run,
            upper_bound: per_run * runs as u64,
            budget: self.schedule.budget(),
            remaining: self.schedule.remaining(),
            resume,
        }
    }

    fn summary(self, saved: Saved, effect_claim: String) -> RunSummary {
        RunSummary {
            pairs: Pairing::for_schedule(&self.schedule),
            id: saved.id,
            created_at: saved.created_at,
            status: if self.schedule.complete() {
                "complete"
            } else {
                "insufficient_evidence"
            },
            pack: self.pack,
            version: self.version,
            model: self.model,
            effort: self.effort,
            executor: self.executor,
            arms: self.schedule.arms().to_vec(),
            budget: self.schedule.budget(),
            remaining: self.schedule.remaining(),
            receipts: self.schedule.receipts(),
            effect_claim,
        }
    }
}

fn latest(store: &Store, pack: &str) -> Result<Version, String> {
    store
        .pack_versions()
        .map_err(store_error)?
        .into_iter()
        .find(|v| v.id == pack)
        .ok_or_else(|| MISSING.into())
}

fn holdouts(store: &Store) -> Result<Vec<(i64, Class)>, String> {
    let tasks = store
        .evaluations()
        .map_err(store_error)?
        .into_iter()
        .filter(|t| t.split == Split::Holdout)
        .map(|t| (t.id, t.class))
        .collect::<Vec<_>>();
    if !(1..=128).contains(&tasks.len()) {
        return Err("Evaluation requires between 1 and 128 holdouts.".into());
    }
    Ok(tasks)
}

impl CloudAccess {
    pub fn plan_evaluation(
        &self,
        project: &Path,
        pack: &str,
        request: RunRequest,
    ) -> Result<Plan, String> {
        let project = project.canonicalize().map_err(|_| MISSING)?;
        let root = self
            .consent
            .state_root(&project, false)
            .map_err(|_| MISSING)?;
        let store = runs::catalog(&root, &*self.credentials).map_err(store_error)?;
        let candidate = latest(&store, pack)?;
        let (batch, saved, slots) = match request {
            RunRequest::New {
                arms,
                selection,
                budget,
            } => {
                if !(1..=1_000_000_000).contains(&budget) {
                    return Err("Invalid evaluation budget.".into());
                }
                let tasks = holdouts(&store)?;
                for (task, _) in &tasks {
                    if store.evaluation_uses(pack, *task).map_err(store_error)? >= 3 {
                        return Err(UNAVAILABLE.into());
                    }
                }
                let schedule = Schedule::new(&tasks, &arms, budget)?;
                drop(store);
                self.evaluation_consent(&project, &selection)?;
                let mut memories = BTreeMap::new();
                for (task, _) in tasks {
                    let comparison = self.prepare_comparison(
                        &project,
                        task,
                        pack,
                        candidate.version,
                        &selection,
                    )?;
                    if comparison.candidate().content_sha != candidate.content_sha
                        || comparison.task().split != Split::Holdout
                    {
                        return Err(STALE.into());
                    }
                    memories.insert(task, comparison.memory);
                }
                let batch = Batch {
                    pack: pack.to_owned(),
                    version: candidate.version,
                    content_sha: candidate.content_sha.clone(),
                    model: selection.model,
                    effort: selection.effort,
                    executor: "native".into(),
                    schedule,
                    memories,
                    tools_hash: tools_hash(self, &project)?,
                };
                let slots = batch.schedule.pending();
                (batch, None, slots)
            }
            other => {
                let saved = if let RunRequest::Resume(id) = other {
                    store.evaluation_run(id).map_err(store_error)?
                } else {
                    store
                        .latest_evaluation_run(pack, candidate.version)
                        .map_err(store_error)?
                        .ok_or(MISSING)?
                };
                let mut batch = Batch::decode(&saved, &candidate)?;
                batch.schedule.recover();
                let mut exhausted = BTreeSet::new();
                for (task, _) in batch.schedule.tasks() {
                    if store.evaluation_uses(pack, *task).map_err(store_error)? >= 3 {
                        exhausted.insert(*task);
                    }
                }
                let slots = batch.schedule.pending_excluding(&exhausted);
                drop(store);
                if !slots.is_empty() {
                    seconds(saved.created_at)?;
                    self.evaluation_consent(&project, &batch.selection()?)?;
                    if batch.tools_hash != tools_hash(self, &project)? {
                        return Err(STALE.into());
                    }
                }
                (batch, Some(saved), slots)
            }
        };
        let preview = batch.preview(&candidate, saved.as_ref().map(|s| s.id), &slots);
        Ok(Plan {
            slots,
            #[cfg(test)]
            recordings: BTreeMap::new(),
            project,
            root,
            preview,
            batch,
            saved,
        })
    }

    fn evaluation_consent(&self, project: &Path, selection: &Selection) -> Result<(), String> {
        if selection.deepseek() {
            return Err("unsupported_evaluation_provider".into());
        }
        self.authorize_model(project, selection)
            .map_err(|_| REFUSED)?;
        if !selection.local() && !self.check_consent(project) {
            return Err(REFUSED.into());
        }
        Ok(())
    }

    pub async fn run_evaluation(
        &self,
        plan: Plan,
        consent: impl FnOnce(&RunPreview) -> bool,
    ) -> Result<RunSummary, String> {
        let Plan {
            slots,
            #[cfg(test)]
            recordings,
            project,
            root,
            preview,
            mut batch,
            saved,
        } = plan;
        if !slots.is_empty() && !consent(&preview) {
            return Err("Evaluation declined. No runs started.".into());
        }
        if self
            .consent
            .state_root(&project, false)
            .map_err(|_| MISSING)?
            != root
        {
            return Err(STALE.into());
        }
        let _lease = runs::lease(&root).map_err(store_error)?;
        let catalog = || runs::catalog(&root, &*self.credentials).map_err(store_error);
        let selection = batch.selection()?;
        if !slots.is_empty() {
            self.evaluation_consent(&project, &selection)?;
            if tools_hash(self, &project)? != batch.tools_hash {
                return Err(STALE.into());
            }
            for snapshot in batch.memories.values() {
                if !snapshot.current(self, &project, &selection)? {
                    return Err(STALE.into());
                }
            }
        }
        let mut saved = {
            let store = catalog()?;
            let candidate = latest(&store, &batch.pack)?;
            if candidate.version != batch.version || candidate.content_sha != batch.content_sha {
                return Err(STALE.into());
            }
            if let Some(saved) = saved {
                let current = store.evaluation_run(saved.id).map_err(store_error)?;
                if current.revision != saved.revision || current.body != saved.body {
                    return Err(STALE.into());
                }
                if slots.is_empty() {
                    return Ok(batch.summary(saved, candidate.effect_claim));
                }
                seconds(saved.created_at)?;
                saved
            } else {
                if holdouts(&store)? != batch.schedule.tasks() {
                    return Err(STALE.into());
                }
                let tasks = batch.memories.keys().copied().collect::<Vec<_>>();
                store
                    .new_evaluation_run(
                        &batch.pack,
                        batch.version,
                        &batch.content_sha,
                        &tasks,
                        &batch.encode()?,
                    )
                    .map_err(store_error)?
            }
        };
        // An unstarted arm keeps its original allocation, even if another arm
        // of this task has already reached the lifetime retry limit.
        let mut retried = BTreeSet::new();
        for slot in slots {
            let memory = batch.memories.get(&slot.task).ok_or(STALE)?.clone();
            let comparison = self.load_comparison(
                &project,
                slot.task,
                &batch.pack,
                batch.version,
                &selection,
                trial::Load::Evaluation(Some(memory)),
            )?;
            if comparison.candidate().content_sha != batch.content_sha
                || comparison.task().class != slot.class
                || comparison.task().split != Split::Holdout
                || tools_hash(self, &project)? != batch.tools_hash
            {
                return Err(STALE.into());
            }
            let left = seconds(saved.created_at)?;
            let retry =
                (batch.schedule.is_retry(slot) && retried.insert(slot.task)).then_some(slot.task);
            batch.schedule.start(slot)?;
            saved = catalog()?
                .update_evaluation_run(saved.id, saved.revision, &batch.encode()?, retry.as_slice())
                .map_err(store_error)?;
            let trial = Trial::scheduled(
                self,
                &comparison,
                slot.arm,
                slot.limit,
                left,
                saved.created_at,
            );
            #[cfg(test)]
            let trial = trial.with_recording(recordings.get(&(slot.task, slot.arm)));
            let receipt = trial.execute().await;
            batch.schedule.finish(receipt)?;
            saved = catalog()?
                .update_evaluation_run(saved.id, saved.revision, &batch.encode()?, &[])
                .map_err(store_error)?;
        }
        Ok(batch.summary(saved, preview.effect_claim))
    }
}
