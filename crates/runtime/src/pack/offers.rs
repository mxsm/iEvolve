use super::proposal::{Proposal, REVISIONS, build};
use crate::CloudAccess;
use ievolve_store::{Store, StoreError, practice::Verdict, proposals::Rejection};
use std::path::Path;
#[derive(serde::Serialize)]
pub struct Offer {
    pub id: i64,
    #[serde(flatten)]
    pub(crate) proposal: Proposal,
}

pub(crate) fn prepare(store: &Store) -> Result<(), StoreError> {
    let settings = store.queue_settings()?;
    if !settings.enabled || settings.paused || !store.collecting()? {
        return Ok(());
    }
    for review in store.reviews()? {
        if let Ok(plan) = build(&review) {
            store.offer_pack(plan.review, &plan.key)?;
        }
    }
    Ok(())
}

pub(crate) fn checked(store: &Store) -> Result<Vec<Offer>, StoreError> {
    let reviews = store
        .reviews()?
        .into_iter()
        .map(|r| (r.id, r))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut offers = Vec::new();
    for saved in store.pack_proposals()? {
        let report = reviews.get(&saved.review).ok_or(StoreError::Corrupt)?;
        let wrong = store
            .practice_attempts(saved.id)?
            .into_iter()
            .filter(|v| *v == Verdict::EvidenceMismatch)
            .count();
        let proposal = build(report)
            .and_then(|p| p.revise((wrong + 1).min(REVISIONS)))
            .map_err(|_| StoreError::Corrupt)?;
        if saved.key != proposal.key {
            return Err(StoreError::Corrupt);
        }
        offers.push(Offer {
            id: saved.id,
            proposal,
        });
    }
    Ok(offers)
}

impl CloudAccess {
    pub fn proposals(&self, project: &Path) -> Result<Vec<Offer>, StoreError> {
        let store = self
            .project_store(project)
            .map_err(|_| StoreError::InvalidQueue)?;
        // Recover proposals if the previous session ended between saving its
        // explanation and running the static check.
        prepare(&store)?;
        super::history::eligible(&store, project)
    }

    pub fn reject_proposal(&self, project: &Path, id: i64, reason: &str) -> Result<(), StoreError> {
        let store = self
            .project_store(project)
            .map_err(|_| StoreError::InvalidQueue)?;
        if !super::history::eligible(&store, project)?
            .iter()
            .any(|p| p.id == id)
        {
            return Err(StoreError::InvalidQueue);
        }
        let key = self
            .memory_key(&store)
            .map_err(|_| StoreError::Credential)?;
        store.reject_pack(id, reason, &key)
    }

    pub fn pack_rejections(&self, project: &Path) -> Result<Vec<Rejection>, StoreError> {
        self.project_store(project)
            .map_err(|_| StoreError::InvalidQueue)?
            .rejected_packs()
    }
}
