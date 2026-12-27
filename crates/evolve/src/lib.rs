//! Cooperative background work. The runtime supplies each bounded step.
#![cfg(feature = "learning")]

pub mod schedule;
pub mod trial;
pub mod verdict;

pub use ievolve_store::queue::{Control, Failure, Job, Kind, Reason, Settings};
use ievolve_store::{
    Store, StoreError,
    consent::{ConsentStore, Level},
    credentials::Credentials,
};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

pub const DAILY_MICROS: u64 = 500_000;
pub const CLOUD_MODEL: &str = "gpt-6-luna";

#[derive(Debug, Serialize)]
pub struct Status {
    pub settings: Settings,
    pub pending: Vec<Job>,
    pub failures: Vec<Failure>,
    pub foreground: bool,
    pub spent_micros: u64,
    pub daily_limit_micros: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Off,
    Paused,
    Busy,
    Empty,
    NoProvider,
    Limit,
    Advanced,
    /// The attempt gave no result. The job waits or was given up.
    Failed,
    Cleared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Local,
    Cloud {
        model: &'static str,
        max_micros: u64,
    },
}

/// A step has one safe stopping point and at most one provider request.
pub struct Checkpoint {
    pub done: bool,
    pub used_micros: u64,
}

pub struct Capacity {
    pub local: bool,
    pub cloud_ceiling: Option<u64>,
}

pub struct Queue<'a> {
    consent: &'a ConsentStore,
    credentials: &'a dyn Credentials,
    project: PathBuf,
    root: PathBuf,
}

impl<'a> Queue<'a> {
    pub fn open(
        consent: &'a ConsentStore,
        credentials: &'a dyn Credentials,
        project: &Path,
    ) -> Result<Self, StoreError> {
        let project = project.canonicalize()?;
        let root = consent
            .state_root(&project, true)
            .map_err(|_| StoreError::InvalidQueue)?;
        Ok(Self {
            consent,
            credentials,
            project,
            root,
        })
    }

    fn store(&self) -> Result<Store, StoreError> {
        // Revalidate project and state identity on every checkpoint.
        let root = self
            .consent
            .state_root(&self.project, false)
            .map_err(|_| StoreError::InvalidQueue)?;
        if root != self.root {
            return Err(StoreError::InvalidQueue);
        }
        Store::wait_in(&root, self.credentials)
    }

    fn cloud_allowed(&self) -> Result<bool, StoreError> {
        let settings = self
            .consent
            .settings(&self.project)
            .map_err(|_| StoreError::InvalidQueue)?;
        Ok(settings.openai && settings.level != Level::Local)
    }

    pub fn status(&self) -> Result<Status, StoreError> {
        let (settings, pending, failures) = {
            let store = self.store()?;
            (store.queue_settings()?, store.pending()?, store.failures()?)
        };
        Ok(Status {
            settings,
            pending,
            failures,
            foreground: self.consent.foreground_active()?,
            spent_micros: self.consent.background_spent(today()?)?,
            daily_limit_micros: DAILY_MICROS,
        })
    }

    pub fn control(&self, action: Control) -> Result<(), StoreError> {
        if action == Control::AllowCloud && !self.cloud_allowed()? {
            return Err(StoreError::InvalidQueue);
        }
        self.store()?.queue_control(action)
    }

    pub fn enqueue(&self, run: &str, kind: Kind, priority: i32) -> Result<bool, StoreError> {
        self.store()?.enqueue(run, kind, priority)
    }

    /// The host waits for an idle opportunity after a pause or a blocked step.
    /// Dropping this future cancels the worker without a detached service.
    pub async fn drive(
        &self,
        mut next: impl AsyncFnMut(Option<Progress>) -> Option<Capacity>,
        mut execute: impl AsyncFnMut(Job, Provider) -> Result<Checkpoint, StoreError>,
    ) -> Result<(), StoreError> {
        let mut last = None;
        while let Some(capacity) = next(last).await {
            last = Some(self.step(capacity, &mut execute).await?);
        }
        Ok(())
    }

    /// Only the worker lease spans a request. The foreground and the catalog
    /// stay available, including to other iEvolve processes.
    pub async fn step(
        &self,
        capacity: Capacity,
        execute: impl AsyncFnOnce(Job, Provider) -> Result<Checkpoint, StoreError>,
    ) -> Result<Progress, StoreError> {
        self.process(
            capacity,
            None,
            async move |job, provider| {
                let result = execute(job, provider).await?;
                Ok((result.done, result.used_micros))
            },
            |store, job, done| store.advance_job(job, done),
        )
        .await
    }

    /// Settle the reservation before committing the staged output and its
    /// checkpoint in a single store transaction. No store lock spans inference.
    pub async fn process<T>(
        &self,
        capacity: Capacity,
        expected: Option<&Job>,
        execute: impl AsyncFnOnce(Job, Provider) -> Result<(T, u64), StoreError>,
        commit: impl FnOnce(&Store, &Job, T) -> Result<bool, StoreError>,
    ) -> Result<Progress, StoreError> {
        let mut worker = match self.consent.worker() {
            Ok(worker) => worker,
            Err(StoreError::Busy) => return Ok(Progress::Busy),
            Err(e) => return Err(e),
        };
        if self.consent.foreground_active()? {
            return Ok(Progress::Busy);
        }
        let (job, settings) = {
            let store = self.store()?;
            let settings = store.queue_settings()?;
            if !settings.enabled {
                return Ok(Progress::Off);
            }
            if settings.paused {
                return Ok(Progress::Paused);
            }
            let Some(job) = store.next_job()? else {
                return Ok(Progress::Empty);
            };
            if expected.is_some_and(|e| e != &job) {
                return Ok(Progress::Busy);
            }
            (job, settings)
        };
        let provider = if capacity.local {
            Provider::Local
        } else {
            let Some(ceiling) = capacity.cloud_ceiling.filter(|&n| n > 0) else {
                return Ok(Progress::NoProvider);
            };
            if !settings.cloud || !self.cloud_allowed()? {
                return Ok(Progress::NoProvider);
            }
            if !worker.reserve(today()?, ceiling, DAILY_MICROS)? {
                return Ok(Progress::Limit);
            }
            Provider::Cloud {
                model: CLOUD_MODEL,
                max_micros: ceiling,
            }
        };
        let cloud = matches!(provider, Provider::Cloud { .. });
        // Recheck user controls after reserving, immediately before dispatch.
        let (current, next) = {
            let store = self.store()?;
            (store.queue_settings()?, store.next_job()?)
        };
        let blocked = if !current.enabled {
            Some(Progress::Off)
        } else if current.paused {
            Some(Progress::Paused)
        } else if cloud && (!current.cloud || !self.cloud_allowed()?) {
            Some(Progress::NoProvider)
        } else if next.is_none() {
            Some(Progress::Cleared)
        } else if next.as_ref() != Some(&job) || self.consent.foreground_active()? {
            Some(Progress::Busy)
        } else {
            None
        };
        if let Some(reason) = blocked {
            if cloud {
                worker.settle(0)?;
            }
            return Ok(reason);
        }
        let (result, used) = execute(job.clone(), provider).await?;
        if cloud {
            worker.settle(used)?;
        } else if used != 0 {
            return Err(StoreError::InvalidQueue);
        }
        if commit(&self.store()?, &job, result)? {
            Ok(Progress::Advanced)
        } else {
            Ok(Progress::Cleared)
        }
    }
}

fn today() -> Result<u64, StoreError> {
    Ok(SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|_| StoreError::InvalidQueue)?
        .as_secs()
        / 86400)
}
