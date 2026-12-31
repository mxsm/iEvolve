use crate::{
    CloudAccess,
    pack::practice::{self, Trial},
};
mod idle;
pub use idle::IdleWorker;
pub(crate) mod model;
use crate::json_body;
pub use ievolve_evolve::{Control, Queue, Status};
use std::path::Path;

impl CloudAccess {
    pub(crate) fn foreground(
        &self,
        project: &Path,
    ) -> std::io::Result<ievolve_store::background::Foreground> {
        self.consent
            .settings(project)
            .map_err(std::io::Error::other)?;
        self.consent.foreground().map_err(std::io::Error::other)
    }

    pub fn background(&self, project: &Path) -> Result<Queue<'_>, ievolve_store::StoreError> {
        Queue::open(&self.consent, &*self.credentials, project)
    }
}

use ievolve_evolve::{Capacity, Job, Kind, Progress, Provider};
use ievolve_store::{
    consolidation::Page,
    retrospective::{Finding, Review, ReviewPage},
};

pub(crate) enum Round {
    Consolidate(bool),
    Retrospect,
    Practice,
}

enum Input {
    Memory(Page),
    Review(ReviewPage),
    Practice(Trial),
}

impl Input {
    fn load(store: &Store, project: &Path, job: &Job, cloud: bool) -> Result<Self, StoreError> {
        match job.kind {
            Kind::Review => Ok(Self::Review(store.review_page(job, cloud)?)),
            Kind::Consolidate => Ok(Self::Memory(store.page(job, cloud)?)),
            Kind::Practice => Ok(Self::Practice(Trial::load(store, project, job)?)),
        }
    }
    fn prompt(&self) -> Result<String, StoreError> {
        match self {
            Self::Review(page) => page.prompt(),
            Self::Memory(page) => page.prompt(),
            Self::Practice(trial) => Ok(trial.prompt().unwrap_or_default().to_owned()),
        }
    }
    fn save(self, store: &Store, answer: &str) -> Result<bool, StoreError> {
        match self {
            Self::Review(page) => {
                let saved = store.save_review(page, finding(answer))?;
                if saved {
                    crate::pack::offers::prepare(store)?;
                }
                Ok(saved)
            }
            Self::Practice(trial) => trial.save(store, json_body(answer)),
            Self::Memory(page) => store.save_page(page, suggestions(answer), &"".into()),
        }
    }
}
use ievolve_store::{Store, StoreError, consolidation::Proposal};

pub(crate) fn finding(text: &str) -> Option<Finding> {
    serde_json::from_str(json_body(text)).ok()
}

pub(crate) fn suggestions(text: &str) -> Vec<Proposal> {
    serde_json::from_str::<Vec<serde_json::Value>>(json_body(text))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|item| serde_json::from_value(item).ok())
        .collect()
}

impl CloudAccess {
    /// Take one step of a round, or all of them for a manual request. Manual
    /// work skips only the batching delay. A recording holds a single step.
    pub async fn consolidate(
        &self,
        project: &Path,
        manual: bool,
        record: Option<&Path>,
    ) -> Result<Progress, StoreError> {
        loop {
            let audit = self.model_audit(project.to_path_buf(), None);
            let progress = self
                .organize(project, manual, record, move || {
                    ievolve_netproxy::model::local_ready(|host| audit(host).is_ok())
                })
                .await?;
            // Each step uses up some of the round's evidence.
            if !manual
                || record.is_some()
                || progress != Progress::Advanced
                || !self.round_open(project)?
            {
                return Ok(progress);
            }
        }
    }

    pub(crate) fn round_open(&self, project: &Path) -> Result<bool, StoreError> {
        let jobs = self.background(project)?.status()?.pending;
        Ok(jobs
            .iter()
            .any(|job| job.kind == Kind::Consolidate && job.cursor > 0))
    }

    /// One evidence-backed retrospective. No tools or publishing operations.
    pub async fn retrospect(
        &self,
        project: &Path,
        record: Option<&Path>,
    ) -> Result<Progress, StoreError> {
        let audit = self.model_audit(project.to_path_buf(), None);
        self.round(project, Round::Retrospect, record, move || {
            ievolve_netproxy::model::local_ready(|host| audit(host).is_ok())
        })
        .await
    }

    /// Attempt at most one practice job. Reserved examples have no input route.
    pub async fn practice(
        &self,
        project: &Path,
        record: Option<&Path>,
    ) -> Result<Progress, StoreError> {
        let audit = self.model_audit(project.to_path_buf(), None);
        self.round(project, Round::Practice, record, move || {
            ievolve_netproxy::model::local_ready(|host| audit(host).is_ok())
        })
        .await
    }

    pub fn retrospectives(&self, project: &Path) -> Result<Vec<Review>, StoreError> {
        let Ok(root) = self.consent.state_root(project, false) else {
            return Ok(vec![]);
        };
        if !root.join("state.db").try_exists()? {
            return Ok(vec![]);
        }
        Store::wait_in(&root, &*self.credentials)?.reviews()
    }

    pub(crate) async fn organize(
        &self,
        project: &Path,
        manual: bool,
        record: Option<&Path>,
        probe: impl FnOnce() -> bool + Send + 'static,
    ) -> Result<Progress, StoreError> {
        self.round(project, Round::Consolidate(manual), record, probe)
            .await
    }

    pub(crate) async fn round(
        &self,
        project: &Path,
        round: Round,
        record: Option<&Path>,
        probe: impl FnOnce() -> bool + Send + 'static,
    ) -> Result<Progress, StoreError> {
        let project = project.canonicalize()?;
        let Ok(root) = self.consent.state_root(&project, false) else {
            return Ok(Progress::Off);
        };
        if !root.join("state.db").try_exists()? {
            return Ok(Progress::Off);
        }
        if self.consent.foreground_active()? {
            return Ok(Progress::Busy);
        }
        let job = {
            let store = Store::open_in(&root, &*self.credentials)?;
            let settings = store.queue_settings()?;
            if !settings.enabled {
                return Ok(Progress::Off);
            }
            if settings.paused {
                return Ok(Progress::Paused);
            }
            let work = match round {
                Round::Consolidate(manual) => store.schedule_consolidation(manual)?,
                Round::Retrospect => store.schedule_review()?,
                Round::Practice => {
                    if !settings.local_practice {
                        return Ok(Progress::Off);
                    }
                    if store.next_job()?.is_some_and(|j| j.kind == Kind::Practice) {
                        let worker = match self.consent.worker() {
                            Ok(worker) => worker,
                            Err(StoreError::Busy) => return Ok(Progress::Busy),
                            Err(error) => return Err(error),
                        };
                        store.recover_practice(&worker)?;
                    }
                    practice::schedule(&store, &project)?
                }
            };
            let Some(job) = work else {
                return Ok(Progress::Empty);
            };
            if store.next_job()?.as_ref() != Some(&job) {
                return Ok(Progress::Busy);
            }
            job
        };
        let queue = self.background(&project)?;
        let failed = std::cell::Cell::new(false);
        let local = tokio::task::spawn_blocking(probe)
            .await
            .map_err(|_| StoreError::InvalidQueue)?;
        let job = if !local && job.kind == Kind::Practice {
            let store = Store::wait_in(&root, &*self.credentials)?;
            let Some(next) = Trial::cloud_job(&store, &project, job)? else {
                return Ok(Progress::NoProvider);
            };
            next
        } else {
            job
        };
        let capacity = Capacity {
            local,
            cloud_ceiling: Some(10_000),
        };
        let progress = queue
            .process(
                capacity,
                Some(&job),
                async |job, provider| {
                    let cloud = provider != Provider::Local;
                    let reserved = match provider {
                        Provider::Local => 0,
                        Provider::Cloud { max_micros, .. } => max_micros,
                    };
                    let authorized = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let attempt = async {
                        let mut page = Input::load(
                            &Store::wait_in(&root, &*self.credentials)?,
                            &project,
                            &job,
                            cloud,
                        )?;
                        if let Input::Practice(trial) = &mut page
                            && trial.uses_catalog()
                        {
                            let used = trial
                                .run_catalog(self, &project, &job, provider, record)
                                .await?;
                            // The native verifier supplies the verdict. No model text
                            // or evaluation receipt enters the practice checkpoint.
                            return Ok(((page, String::new()), used));
                        }
                        let prompt = page.prompt()?;
                        let binding = match &page {
                            Input::Practice(_) if prompt.is_empty() => {
                                return Ok(((page, String::new()), 0));
                            }
                            Input::Practice(trial) => Some(trial.binding()),
                            _ => None,
                        };
                        let original_project = project.clone();
                        let input = model::Guard {
                            root: root.clone(),
                            authorized: authorized.clone(),
                            matches: Box::new(move |store, job, cloud, prompt| {
                                if let Some(expected) = &binding {
                                    return Trial::begin(store, job, expected);
                                }
                                Ok(Input::load(store, &original_project, job, cloud)?.prompt()?
                                    == prompt)
                            }),
                        };
                        let result =
                            model::generate(self, &project, &job, provider, &prompt, record, input)
                                .await;
                        let (text, used) = match result {
                            // A failed dispatch has no trustworthy usage. Retire the
                            // attempt and keep the full reservation instead of retrying.
                            Err(_)
                                if job.kind == Kind::Practice
                                    && authorized.load(std::sync::atomic::Ordering::Acquire) =>
                            {
                                (String::new(), reserved)
                            }
                            other => other?,
                        };
                        Ok(((page, text), used))
                    }
                    .await;
                    let sent = authorized.load(std::sync::atomic::Ordering::Acquire);
                    match attempt {
                        Ok((staged, used)) => Ok((Ok(staged), used)),
                        Err(model::Stopped::Job(reason)) => Ok((
                            Err(model::Stopped::Job(reason)),
                            if sent { reserved } else { 0 },
                        )),
                        // Only failures known to precede authorization can
                        // return the entire reservation. Keep unknown costs.
                        Err(err) if !sent => Ok((Err(err), 0)),
                        Err(model::Stopped::Host(err)) => Err(err),
                    }
                },
                |store, job, result| match result {
                    Ok((page, answer)) => page.save(store, &answer),
                    Err(model::Stopped::Host(error)) => Err(error),
                    Err(model::Stopped::Job(reason)) => {
                        failed.set(true);
                        store.fail_job(job, reason)
                    }
                },
            )
            .await?;
        Ok(match progress {
            Progress::Advanced if failed.get() => Progress::Failed,
            other => other,
        })
    }
}
