use super::proposal::{Proposal, REVISIONS, build, for_check, for_version, pack_id};
use crate::CloudAccess;
use ievolve_store::{Store, StoreError, practice::Verdict, proposals::Rejection};
use std::path::Path;
#[cfg(test)]
pub(super) mod tests;
#[derive(serde::Serialize)]
pub struct Offer {
    pub id: i64,
    pub effect_claim: String,
    #[serde(flatten)]
    pub(crate) proposal: Proposal,
    #[serde(skip)]
    pub(crate) saved: bool,
}

pub(crate) fn enabled(store: &Store) -> Result<bool, StoreError> {
    let settings = store.queue_settings()?;
    Ok(settings.enabled && !settings.paused && settings.pack_retention && store.collecting()?)
}

pub(crate) fn prepare(store: &Store) -> Result<(), StoreError> {
    if !enabled(store)? {
        return Ok(());
    }
    for review in store.reviews()? {
        let related = store
            .review_check(&review)?
            .and_then(|check| for_check(&review, &check, 1, 1, None).ok());
        if let Some(plan) = related.or_else(|| build(&review).ok()) {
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
    let versions = store.pack_versions()?;
    for offer in store.pack_proposals()? {
        let report = reviews.get(&offer.review).ok_or(StoreError::Corrupt)?;
        // Never widen an existing literal offer when new history arrives.
        let literal = build(report).is_ok_and(|draft| draft.key == offer.key);
        let check = if literal {
            None
        } else if let Some(check) = store.review_check(report)? {
            Some(check)
        } else {
            // A withdrawn receipt cannot authorize another practice attempt.
            continue;
        };
        let reconstruct = |revision, version, saved| match &check {
            Some(check) => for_check(report, check, revision, version, saved),
            None => for_version(report, revision, version, saved),
        };
        let attempts = store.practice_attempts(offer.id)?;
        let wrong = attempts
            .iter()
            .filter(|&&v| v == Verdict::EvidenceMismatch)
            .count();
        let revision = u32::try_from(wrong + 1)
            .map_err(|_| StoreError::Corrupt)?
            .min(REVISIONS);
        // A later review can replace an exhausted offer for the same path.
        // Keep its versions above every version of the earlier offer.
        let id = pack_id(&offer.key);
        let base = versions
            .iter()
            .find(|v| v.id == id && v.offer_id != Some(offer.id))
            .map_or(0, |v| v.version);
        let version = base.checked_add(revision).ok_or(StoreError::Corrupt)?;
        let latest = versions.iter().find(|v| v.offer_id == Some(offer.id));
        let saved = if let Some(v) = latest {
            if v.id != id || v.review_id != Some(offer.review) {
                return Err(StoreError::Corrupt);
            }
            let bytes = store.pack_content(&v.id, v.version)?;
            let source = serde_json::from_slice(&bytes).map_err(|_| StoreError::Corrupt)?;
            if v.version == version {
                Some(source)
            } else if v.version == version - 1
                && attempts.last() == Some(&Verdict::EvidenceMismatch)
            {
                // Validate the previous draft before proposing a new wording.
                reconstruct(revision - 1, v.version, Some(source))
                    .map_err(|_| StoreError::Corrupt)?;
                None
            } else {
                return Err(StoreError::Corrupt);
            }
        } else {
            // This includes reviews and practice receipts from before packs were saved.
            None
        };
        let persisted = saved.is_some();
        let proposal = reconstruct(revision, version, saved).map_err(|_| StoreError::Corrupt)?;
        if offer.key != proposal.key {
            return Err(StoreError::Corrupt);
        }
        offers.push(Offer {
            id: offer.id,
            effect_claim: latest
                .filter(|v| v.version == version)
                .map_or_else(|| "unproven".into(), |v| v.effect_claim.clone()),
            proposal,
            saved: persisted,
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
