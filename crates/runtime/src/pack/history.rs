use crate::CloudAccess;
use ievolve_store::{Store, StoreError, packs::Draft};
use std::{collections::BTreeMap, path::Path};

#[cfg(test)]
mod tests;

#[derive(serde::Serialize)]
pub struct Hit {
    pub commit: String,
    pub applies: bool,
    pub suspicious: bool,
}

#[derive(serde::Serialize)]
pub struct History {
    /// The latest result, then all of them, oldest first.
    pub practice: Option<ievolve_store::practice::Verdict>,
    pub attempts: Vec<ievolve_store::practice::Verdict>,
    pub id: i64,
    pub review: i64,
    pub effect_claim: String,
    pub changes: Vec<Hit>,
    pub reason: Option<&'static str>,
}

use super::offers::{self, Offer};
use ievolve_policy::pack::{Budget, trigger::*};

pub(crate) fn replay(store: &Store, project: &Path, offer: &Offer) -> Result<History, StoreError> {
    replay_cached(store, project, offer, &mut BTreeMap::new())
}

// Cache decisions only while the caller holds this project's catalog lock.
fn replay_cached(
    store: &Store,
    project: &Path,
    offer: &Offer,
    allowed: &mut BTreeMap<String, bool>,
) -> Result<History, StoreError> {
    let proposal = &offer.proposal;
    let mut report = History {
        practice: None,
        attempts: vec![],
        id: offer.id,
        review: proposal.review,
        effect_claim: offer.effect_claim.clone(),
        changes: vec![],
        reason: Some("history_unavailable"),
    };
    if !super::exercise::permitted(&proposal.path) {
        report.reason = Some("reserved_path");
        return Ok(report);
    }
    let mut failure = None;
    let changes = ievolve_workspace::review::past_filtered(project, &proposal.path, |id| {
        if let Some(&cached) = allowed.get(id) {
            return Ok(cached);
        }
        let permitted = !store.is_holdout_commit(id).map_err(|e| {
            failure = Some(e);
            ievolve_workspace::Error::Rejected
        })?;
        allowed.insert(id.into(), permitted);
        Ok(permitted)
    });
    if let Some(error) = failure {
        return Err(error);
    }
    let Ok(changes) = changes else {
        return Ok(report);
    };
    let pack = proposal.validate().map_err(|_| StoreError::Corrupt)?;
    let mut trials = Trials::default();
    for change in changes {
        // The fixed trigger has a single literal path. Other names and all
        // blob contents can stay in the workspace reader.
        let files = if change.touched {
            vec![FileDiff {
                path: &proposal.path,
                diff: b"",
            }]
        } else {
            vec![]
        };
        let plan = trials
            .evaluate(
                &[(&pack, State::Approved)],
                Change { files, model: None },
                Budget::default(),
                |_, _, _| Answer::Uncertain,
            )
            .map_err(|_| StoreError::Corrupt)?;
        let applies = !plan.actions.is_empty();
        report.changes.push(Hit {
            commit: change.commit,
            applies,
            suspicious: applies && change.cosmetic,
        });
    }
    report.reason = if report.changes.is_empty() {
        Some("no_comparable_history")
    } else if !report.changes.iter().any(|c| c.applies) {
        Some("no_matching_changes")
    } else if report.changes.iter().all(|c| !c.applies || c.suspicious) {
        Some("only_cosmetic_matches")
    } else {
        None
    };
    if report.reason.is_none() && !offer.saved && offers::enabled(store)? {
        let bytes = serde_json::to_vec(&proposal.source).map_err(|_| StoreError::Corrupt)?;
        store.save_pack(Draft {
            id: pack.id(),
            title: pack.title(),
            version: pack.version(),
            bytes: &bytes,
            offer_id: Some(offer.id),
        })?;
    }
    Ok(report)
}

pub(crate) fn eligible(store: &Store, project: &Path) -> Result<Vec<Offer>, StoreError> {
    let mut passed = Vec::new();
    let mut allowed = BTreeMap::new();
    for offer in offers::checked(store)? {
        if store.practice_verdict(offer.id)? == Some(ievolve_store::practice::Verdict::Passed)
            && replay_cached(store, project, &offer, &mut allowed)?
                .reason
                .is_none()
        {
            passed.push(offer);
        }
    }
    Ok(passed)
}

impl CloudAccess {
    pub fn pack_history(&self, project: &Path) -> Result<Vec<History>, StoreError> {
        let store = self
            .project_store(project)
            .map_err(|_| StoreError::InvalidQueue)?;
        offers::prepare(&store)?;
        let mut allowed = BTreeMap::new();
        offers::checked(&store)?
            .iter()
            .map(|offer| {
                let mut report = replay_cached(&store, project, offer, &mut allowed)?;
                report.attempts = store.practice_attempts(offer.id)?;
                report.practice = report.attempts.last().copied();
                Ok(report)
            })
            .collect()
    }
}
