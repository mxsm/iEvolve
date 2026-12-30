//! A registry belongs to one active parent. A handle is the random child
//! session ID and is only looked up here, never opened as a local path.
mod tools;
pub(in crate::question) use tools::install;

use super::*;
use ievolve_core::{ChildState, ChildTask};
use ievolve_workspace::Snapshot;
use std::collections::BTreeMap;
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, watch},
    task::JoinSet,
};

type Result<T> = std::result::Result<T, RunError>;

pub(crate) struct Readers {
    active: Arc<Semaphore>,
    slots: Arc<Semaphore>,
    state: Mutex<Registry>,
}

impl Default for Readers {
    fn default() -> Self {
        Self {
            active: Arc::new(Semaphore::new(4)),
            slots: Arc::new(Semaphore::new(64)),
            state: Default::default(),
        }
    }
}

#[derive(Default)]
struct Registry {
    handles: BTreeMap<String, Job>,
    workers: JoinSet<Result<()>>,
}

struct Job {
    _slot: OwnedSemaphorePermit,
    control: crate::Control,
    baseline: Baseline,
    finished: watch::Receiver<Option<Arc<Completion>>>,
}

struct Completion {
    record: ChildTask,
    conclusion: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Baseline {
    snapshot: Snapshot,
    revision: usize,
}

async fn baseline(host: &Host) -> Result<Baseline> {
    let changes = host.changes.clone();
    tokio::task::spawn_blocking(move || {
        let revision = changes.changed()?.0;
        let snapshot = changes.version()?;
        if changes.changed()?.0 != revision {
            return Err(error("workspace_changed"));
        }
        Ok(Baseline { snapshot, revision })
    })
    .await
    .map_err(|_| error("workspace_unavailable"))?
}

pub(super) struct Launch {
    pool: Arc<Readers>,
    slot: OwnedSemaphorePermit,
    active: OwnedSemaphorePermit,
    baseline: Baseline,
}

fn failed() -> RunError {
    error("child_unavailable")
}

impl Drop for Job {
    fn drop(&mut self) {
        self.control.cancel();
    }
}

impl Readers {
    /// A summary may outlive the tool result that introduced the handle.
    /// Carry just the identifiers. No task text, answers or delegated powers.
    pub(crate) fn handles(&self) -> Result<Vec<String>> {
        Ok(self
            .state
            .lock()
            .map_err(|_| failed())?
            .handles
            .keys()
            .cloned()
            .collect())
    }

    async fn reserve(self: &Arc<Self>, host: &Host) -> Result<Launch> {
        let limit = |_| error("child_limit");
        let slot = self.slots.clone().try_acquire_owned().map_err(limit)?;
        let active = self.active.clone().try_acquire_owned().map_err(limit)?;
        Ok(Launch {
            pool: self.clone(),
            slot,
            active,
            baseline: baseline(host).await?,
        })
    }

    /// Drain before the parent checks its work or emits final receipts. The
    /// JoinSet also aborts its tasks if the entire controller is dropped.
    pub(in crate::question) async fn shutdown(&self) -> Result<()> {
        let mut state = std::mem::take(&mut *self.state.lock().map_err(|_| failed())?);
        for job in state.handles.values() {
            job.control.cancel();
        }
        let mut failure = None;
        while let Some(outcome) = state.workers.join_next().await {
            if let Err(e) = outcome.map_err(|_| failed()).and_then(|r| r) {
                failure = Some(e);
            }
        }
        failure.map_or(Ok(()), Err)
    }
}

async fn publish(channel: crate::interaction::Channel, task: ChildTask) -> Result<()> {
    tokio::task::spawn_blocking(move || channel.request(AgentEvent::Child(task)))
        .await
        .map_err(|_| failed())??;
    Ok(())
}

impl Launch {
    pub(super) async fn spawn(
        self,
        host: &Arc<Host>,
        id: String,
        control: crate::Control,
        account: Arc<Mutex<Meter>>,
        run: impl Future<Output = Result<ToolOutput>> + Send + 'static,
    ) -> Result<ToolOutput> {
        let Self {
            pool,
            slot,
            active,
            baseline: start,
        } = self;
        let mut record = ChildTask {
            child: id.clone(),
            baseline: start.snapshot.to_string(),
            state: ChildState::Running,
            requests: 0,
            tokens: Default::default(),
            usd_micros: 0,
        };
        let channel = host.channel.clone();
        publish(channel.clone(), record.clone()).await?;
        let (done, finished) = watch::channel(None);
        let mut registry = pool.state.lock().map_err(|_| failed())?;
        let job = Job {
            _slot: slot,
            control: control.clone(),
            baseline: start,
            finished,
        };
        registry.handles.insert(id.clone(), job);
        let host = host.clone();
        registry.workers.spawn(async move {
            let outcome = run.await;
            let current = baseline(&host).await;
            let mut conclusion = None;
            record.state = if control.cancelled() {
                ChildState::Cancelled
            } else if current.ok() != Some(start) {
                ChildState::Stale
            } else if let Ok(output) = outcome
                && output.ok
            {
                conclusion = Some(output.output);
                ChildState::Completed
            } else {
                ChildState::Failed
            };
            // Read only this stream's receipts. Meter already charged the
            // shared ledger. Polling a handle never interacts with it.
            for event in account.lock().map_err(|_| failed())?.receipts() {
                if let AgentEvent::Usage { tokens, usd_micros } = event {
                    record.requests += 1;
                    record.tokens.input = record.tokens.input.saturating_add(tokens.input);
                    record.tokens.output = record.tokens.output.saturating_add(tokens.output);
                    record.tokens.cached = record.tokens.cached.saturating_add(tokens.cached);
                    record.tokens.cache_write =
                        record.tokens.cache_write.saturating_add(tokens.cache_write);
                    record.tokens.reasoning =
                        record.tokens.reasoning.saturating_add(tokens.reasoning);
                    record.usd_micros = record
                        .usd_micros
                        .saturating_add(usd_micros.unwrap_or_default());
                }
            }
            publish(channel, record.clone()).await?;
            drop(active);
            done.send_replace(Some(Arc::new(Completion { record, conclusion })));
            Ok(())
        });
        Ok(reply(json!({"handle":id, "state":"running"})))
    }
}

fn reply(value: Value) -> ToolOutput {
    ToolOutput {
        ok: true,
        image: None,
        output: value.to_string(),
    }
}
