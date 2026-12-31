//! Native practice keeps the queue's identity and allowance on every request.
use super::*;
use crate::{
    CloudAccess,
    background::model,
    eval::{Arm, Class, Missing, Outcome, Receipt, Split},
};
use ievolve_evolve::Provider;
use std::sync::Arc;

pub(super) fn select(store: &Store, pattern: &str, offer: i64) -> Result<Option<i64>, StoreError> {
    // Rotate through at most three matching positives. A holdout must be
    // excluded by the database before we open even a single task body.
    let mut eligible = Vec::new();
    for task in store.practice_tasks()? {
        if task.class != Class::Positive {
            continue;
        }
        let (_, body) = store.practice_input(task.id)?;
        if crate::eval::matches_practice(&body, pattern) {
            eligible.push(task.id);
            if eligible.len() >= ievolve_store::practice::ATTEMPTS {
                break;
            }
        }
    }
    if eligible.is_empty() {
        return Ok(None);
    }
    let index = store.practice_attempts(offer)?.len() % eligible.len();
    Ok(Some(eligible[index]))
}

fn outcome(receipt: &Receipt) -> Verdict {
    match receipt.outcome {
        Outcome::Missing(Missing::Interrupted) => Verdict::Interrupted,
        Outcome::Missing(_) => Verdict::Unavailable,
        Outcome::Passed
            if receipt.arm == Arm::D
                && receipt.class == Class::Positive
                && receipt.triggered
                && receipt.checks_run > 0
                && !receipt.permission_violation
                && receipt.within_budget =>
        {
            Verdict::Passed
        }
        _ => Verdict::EvidenceMismatch,
    }
}

impl Trial {
    pub(crate) fn uses_catalog(&self) -> bool {
        self.catalog.is_some()
    }

    pub(crate) async fn run_catalog(
        &mut self,
        owner: &CloudAccess,
        project: &Path,
        job: &Job,
        provider: Provider,
        record: Option<&Path>,
    ) -> Result<u64, StoreError> {
        if !cfg!(test) && record.is_some() {
            return Err(StoreError::InvalidQueue);
        }
        let (selection, limit) = match provider {
            Provider::Cloud { model, max_micros } => {
                (crate::select(model, Some("none")), max_micros)
            }
            Provider::Local => (crate::select(crate::LOCAL_MODEL, None), 0),
        };
        let selection = selection.map_err(|_| StoreError::InvalidQueue)?;
        let local = selection.local();
        let catalog = self.catalog.as_ref().ok_or(StoreError::InvalidQueue)?;
        let task = catalog.task;
        let comparison = owner
            .prepare_practice(project, task, &catalog.pack, catalog.version, &selection)
            .map_err(|_| StoreError::InvalidEvaluation)?;
        if comparison.task().split != Split::Practice
            || comparison.task().class != Class::Positive
            || comparison.candidate().offer_id != Some(self.ticket.offer())
            || comparison.candidate().state != "draft"
        {
            return Err(StoreError::InvalidQueue);
        }
        let settings = model::active(owner, project, job, local)?;
        if !settings.local_practice || !local && !settings.practice_cloud {
            return Err(StoreError::InvalidQueue);
        }
        let root = owner
            .consent
            .state_root(project, false)
            .map_err(|_| StoreError::InvalidQueue)?;
        {
            let store = Store::wait_in(&root, &*owner.credentials)?;
            if !store.practice_tasks()?.iter().any(|entry| entry.id == task)
                || !Self::begin(&store, job, &self.binding())?
            {
                return Err(StoreError::InvalidQueue);
            }
        }
        let ticket = self.ticket.clone();
        let access = owner.clone();
        let current = job.clone();
        let project = project.to_owned();
        let guard = Arc::new(move || {
            if !model::active(&access, &project, &current, local)
                .is_ok_and(|settings| settings.local_practice && (local || settings.practice_cloud))
            {
                return false;
            }
            let Ok(store) = ievolve_store::eval::runs::catalog(&root, &*access.credentials) else {
                return false;
            };
            matches!(store.practice_in_progress(&ticket), Ok(true))
                && store.practice_tasks().is_ok_and(|list| {
                    list.iter()
                        .any(|t| t.id == task && t.class == Class::Positive)
                })
        });
        let result = owner
            .execute_practice(&comparison, limit, guard, record)
            .await;
        let (verdict, used) = match result {
            Ok(receipt) => {
                #[cfg(all(test, feature = "live"))]
                if record.is_some() {
                    eprintln!(
                        "Trial, 1 receipts, {} microdollars, {} input and {} output tokens",
                        receipt.usd_micros, receipt.input_tokens, receipt.output_tokens
                    );
                    eprintln!("Observed trial {receipt:?}");
                }
                let charged = if receipt.charge_uncertain {
                    limit
                } else {
                    receipt.usd_micros
                };
                (outcome(&receipt), charged)
            }
            Err(_) => (Verdict::Interrupted, limit),
        };
        if let Some(plan) = &mut self.catalog {
            plan.verdict = Some(verdict);
        }
        Ok(used)
    }
}
