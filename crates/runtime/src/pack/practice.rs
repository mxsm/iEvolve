//! Only a verified evidence request can enter a tool-free practice round.
use super::{exercise::Exercise, history, offers};
use ievolve_store::{
    Store, StoreError,
    practice::{Ticket, Verdict},
    queue::Job,
};
use std::path::Path;

pub(crate) struct Trial {
    ticket: Ticket,
    key: String,
    exercise: Option<Exercise>,
}

pub(crate) fn schedule(store: &Store, project: &Path) -> Result<Option<Job>, StoreError> {
    if !offers::enabled(store)? {
        return Ok(None);
    }
    if let Some(job) = store.next_job()? {
        return Ok(store.practice_ticket(&job)?.map(|_| job));
    }
    offers::prepare(store)?;
    for offer in offers::checked(store)? {
        if (offer.saved && store.practice_verdict(offer.id)? == Some(Verdict::Passed))
            || history::replay(store, project, &offer)?.reason.is_some()
            // The literal exercise cannot validate a pre-write gate or execute checks.
            || offer.proposal.related_pattern().is_some()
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
    pub(crate) fn load(store: &Store, project: &Path, job: &Job) -> Result<Self, StoreError> {
        let ticket = store
            .practice_ticket(job)?
            .ok_or(StoreError::InvalidQueue)?;
        let offer = offers::checked(store)?
            .into_iter()
            .find(|o| o.id == ticket.offer())
            .ok_or(StoreError::InvalidQueue)?;
        let exercise = if offer.proposal.related_pattern().is_none()
            && history::replay(store, project, &offer)?.reason.is_none()
        {
            Exercise::new(project, &offer.proposal).ok()
        } else {
            None
        };
        Ok(Self {
            ticket,
            key: offer.proposal.key,
            exercise,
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
        let verdict = match self.exercise {
            None => Verdict::Unavailable,
            Some(_) if answer.is_empty() => Verdict::Interrupted,
            Some(ex) if ex.matches(answer) => Verdict::Passed,
            Some(_) => Verdict::EvidenceMismatch,
        };
        store.finish_practice(&self.ticket, verdict)
    }
}
