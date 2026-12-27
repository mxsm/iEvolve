use crate::CloudAccess;
mod idle;
pub use idle::IdleWorker;
pub(crate) mod model;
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

use ievolve_evolve::{Capacity, Progress, Provider};
use ievolve_store::{Store, StoreError, consolidation::Proposal};

pub(crate) fn suggestions(text: &str) -> Vec<Proposal> {
    let text = text.trim();
    let text = text
        .strip_prefix("```json")
        .or_else(|| text.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(text);
    serde_json::from_str::<Vec<serde_json::Value>>(text)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|item| serde_json::from_value(item).ok())
        .collect()
}

impl CloudAccess {
    /// Run at most one round. Manual work skips only the batching delay.
    pub async fn consolidate(
        &self,
        project: &Path,
        manual: bool,
        record: Option<&Path>,
    ) -> Result<Progress, StoreError> {
        let audit = self.model_audit(project.to_path_buf(), true);
        self.organize(project, manual, record, move || {
            ievolve_netproxy::model::local_ready(|host| audit(host).is_ok())
        })
        .await
    }

    pub(crate) async fn organize(
        &self,
        project: &Path,
        manual: bool,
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
            let Some(job) = store.schedule_consolidation(manual)? else {
                return Ok(Progress::Empty);
            };
            if store.next_job()?.as_ref() != Some(&job) {
                return Ok(Progress::Busy);
            }
            job
        };
        let queue = self.background(&project)?;
        let local = tokio::task::spawn_blocking(probe)
            .await
            .map_err(|_| StoreError::InvalidQueue)?;
        let capacity = Capacity {
            local,
            cloud_ceiling: Some(10_000),
        };
        queue
            .process(
                capacity,
                Some(&job),
                async |job, provider| {
                    let cloud = provider != Provider::Local;
                    let authorized = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let input = model::Guard {
                        root: root.clone(),
                        authorized: authorized.clone(),
                        matches: |store, job, cloud, prompt| {
                            Ok(store.page(job, cloud)?.prompt()? == prompt)
                        },
                    };
                    let attempt = async {
                        let page = Store::wait_in(&root, &*self.credentials)?.page(&job, cloud)?;
                        let prompt = page.prompt()?;
                        let (text, used) =
                            model::generate(self, &project, &job, provider, &prompt, record, input)
                                .await?;
                        Ok(((page, suggestions(&text)), used))
                    }
                    .await;
                    match attempt {
                        Ok((staged, used)) => Ok((Ok(staged), used)),
                        // Only failures known to precede authorization can
                        // return the entire reservation. Keep unknown costs.
                        Err(err) if !authorized.load(std::sync::atomic::Ordering::Acquire) => {
                            Ok((Err(err), 0))
                        }
                        Err(err) => Err(err),
                    }
                },
                |store, _, result| {
                    let (page, plans) = result?;
                    store.save_page(page, plans, &"".into())
                },
            )
            .await
    }
}
