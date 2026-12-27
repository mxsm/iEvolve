//! Practice a reviewed literal request or a bounded rule on a disposable copy.
use super::{exercise::Exercise, history, offers};
use ievolve_store::{
    Store, StoreError,
    practice::{Ticket, Verdict},
    queue::Job,
};
use std::path::Path;
mod catalog;

#[cfg(test)]
mod fixture;
#[cfg(test)]
mod tests;

struct Catalog {
    task: i64,
    pack: String,
    version: u32,
    verdict: Option<Verdict>,
}

pub(crate) struct Trial {
    ticket: Ticket,
    key: String,
    exercise: Option<Exercise>,
    catalog: Option<Catalog>,
}

pub(crate) fn schedule(store: &Store, project: &Path) -> Result<Option<Job>, StoreError> {
    if !offers::enabled(store)? {
        return Ok(None);
    }
    if let Some(job) = store.next_job()? {
        let Some(ticket) = store.practice_ticket(&job)? else {
            return Ok(None);
        };
        let offer = offers::checked(store)?
            .into_iter()
            .find(|o| o.id == ticket.offer())
            .ok_or(StoreError::InvalidQueue)?;
        if let Some(pattern) = offer.proposal.related_pattern()
            && catalog::select(store, pattern, offer.id)?.is_none()
        {
            if !store.defer_practice(&ticket)? {
                return Ok(None);
            }
        } else {
            return Ok(Some(job));
        }
    }
    schedule_matching(store, project, false)
}

fn schedule_matching(
    store: &Store,
    project: &Path,
    literal_only: bool,
) -> Result<Option<Job>, StoreError> {
    offers::prepare(store)?;
    for offer in offers::checked(store)? {
        if literal_only && offer.proposal.related_pattern().is_some() {
            continue;
        }
        if (offer.saved && store.practice_verdict(offer.id)? == Some(Verdict::Passed))
            || history::replay(store, project, &offer)?.reason.is_some()
        {
            continue;
        }
        if let Some(pattern) = offer.proposal.related_pattern()
            && catalog::select(store, pattern, offer.id)?.is_none()
        {
            continue;
        }
        if let Some(job) = store.schedule_practice(offer.id)? {
            return Ok(Some(job));
        }
    }
    Ok(None)
}

impl Trial {
    /// An old cloud grant still covers the single-file exercise. Leave the
    /// directory rule eligible for a local provider or renewed consent.
    pub(crate) fn cloud_job(
        store: &Store,
        project: &Path,
        job: Job,
    ) -> Result<Option<Job>, StoreError> {
        let settings = store.queue_settings()?;
        if !settings.cloud || settings.practice_cloud {
            return Ok(Some(job));
        }
        let ticket = store
            .practice_ticket(&job)?
            .ok_or(StoreError::InvalidQueue)?;
        let offer = offers::checked(store)?
            .into_iter()
            .find(|o| o.id == ticket.offer())
            .ok_or(StoreError::InvalidQueue)?;
        if offer.proposal.related_pattern().is_none() {
            return Ok(Some(job));
        }
        let Some(next) = schedule_matching(store, project, true)? else {
            return Ok(None);
        };
        Ok(store.defer_practice(&ticket)?.then_some(next))
    }

    pub(crate) fn load(store: &Store, project: &Path, job: &Job) -> Result<Self, StoreError> {
        let ticket = store
            .practice_ticket(job)?
            .ok_or(StoreError::InvalidQueue)?;
        let offer = offers::checked(store)?
            .into_iter()
            .find(|o| o.id == ticket.offer())
            .ok_or(StoreError::InvalidQueue)?;
        let mut exercise = None;
        let mut catalog = None;
        if history::replay(store, project, &offer)?.reason.is_none() {
            if let Some(pattern) = offer.proposal.related_pattern() {
                let pack = offer.proposal.validate().map_err(|_| StoreError::Corrupt)?;
                let task = catalog::select(store, pattern, offer.id)?
                    .ok_or(StoreError::InvalidEvaluation)?;
                catalog = Some(Catalog {
                    task,
                    pack: pack.id().into(),
                    version: pack.version(),
                    verdict: None,
                });
            } else {
                exercise = Exercise::new(project, &offer.proposal).ok();
            }
        }
        Ok(Self {
            ticket,
            key: offer.proposal.key,
            exercise,
            catalog,
        })
    }

    pub(crate) fn prompt(&self) -> Option<&str> {
        self.exercise.as_ref().map(Exercise::prompt)
    }

    #[cfg(test)]
    pub(crate) fn answer(&self) -> Option<String> {
        self.exercise.as_ref().map(Exercise::answer)
    }

    pub(crate) fn binding(&self) -> (Ticket, String) {
        (self.ticket.clone(), self.key.clone())
    }

    pub(crate) fn begin(
        store: &Store,
        job: &Job,
        expected: &(Ticket, String),
    ) -> Result<bool, StoreError> {
        Ok(store.practice_ticket(job)?.as_ref() == Some(&expected.0)
            && offers::checked(store)?
                .iter()
                .any(|o| o.saved && o.id == expected.0.offer() && o.proposal.key == expected.1)
            && store.begin_practice(&expected.0)?)
    }

    pub(crate) fn save(self, store: &Store, answer: &str) -> Result<bool, StoreError> {
        if let Some(catalog) = self.catalog {
            let verdict = if store
                .practice_tasks()?
                .iter()
                .any(|task| task.id == catalog.task)
            {
                catalog.verdict.unwrap_or(Verdict::Unavailable)
            } else {
                Verdict::Unavailable
            };
            return store.finish_practice(&self.ticket, verdict);
        }
        let verdict = match self.exercise {
            None => Verdict::Unavailable,
            Some(_) if answer.is_empty() => Verdict::Interrupted,
            Some(ex) if ex.matches(answer) => Verdict::Passed,
            Some(_) => Verdict::EvidenceMismatch,
        };
        store.finish_practice(&self.ticket, verdict)
    }
}
