use crate::CloudAccess;
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use tokio::sync::watch;

/// Own this handle for the lifetime of one interactive controller.
#[must_use]
pub struct IdleWorker {
    project: Option<watch::Sender<PathBuf>>,
    idle: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl CloudAccess {
    pub fn idle_worker(&self, project: &Path) -> io::Result<IdleWorker> {
        let mut client = self.clone();
        // A fork must release the original controller and its model choice.
        client.lease = None;
        client.selection = None;
        client.folder = None;
        IdleWorker::spawn(project, async move |root: PathBuf| {
            // Retry on the next idle tick without failing the foreground task.
            if matches!(
                client.retrospect(&root, None).await,
                Ok(ievolve_evolve::Progress::Empty)
            ) && matches!(
                client.consolidate(&root, false, None).await,
                Ok(ievolve_evolve::Progress::Empty)
            ) {
                let _ = client.practice(&root, None).await;
            }
        })
    }
}

impl IdleWorker {
    fn spawn(
        project: &Path,
        mut step: impl AsyncFnMut(PathBuf) + Send + 'static,
    ) -> io::Result<Self> {
        let (project, mut current) = watch::channel(project.to_owned());
        let idle = Arc::new(AtomicBool::new(true));
        let ready = idle.clone();
        let thread = thread::Builder::new()
            .name("ievolve-idle".into())
            .spawn(move || {
                // The TUI blocks the main thread while waiting for input.
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                runtime.block_on(async {
                    loop {
                        let root = current.borrow_and_update().clone();
                        tokio::select! {
                            biased;
                            changed = current.changed() => {
                                if changed.is_err() {
                                    break;
                                }
                            }
                            _ = async {
                                if ready.load(Ordering::Acquire) {
                                    step(root).await;
                                }
                                tokio::time::sleep(Duration::from_secs(30)).await;
                            } => {}
                        }
                    }
                });
            })?;
        Ok(Self {
            project: Some(project),
            idle,
            thread: Some(thread),
        })
    }

    /// Foreground tasks preempt at checkpoints. Switching projects immediately
    /// drops the old future, even when a model response is still pending.
    pub fn update(&self, project: &Path, idle: bool) {
        if let Some(sender) = &self.project {
            sender.send_if_modified(|current| {
                self.idle.store(idle, Ordering::Release);
                if current.as_path() == project {
                    return false;
                }
                *current = project.to_owned();
                true
            });
        }
    }
}

impl Drop for IdleWorker {
    fn drop(&mut self) {
        drop(self.project.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    struct InFlight(mpsc::Sender<()>);

    impl Drop for InFlight {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }

    #[test]
    fn switching_projects_and_closing_drop_pending_work() -> Result<(), Box<dyn std::error::Error>>
    {
        let (started, runs) = mpsc::channel();
        let (stopped, drops) = mpsc::channel();
        let worker = IdleWorker::spawn(Path::new("first"), async move |project| {
            let _pending = InFlight(stopped.clone());
            let _ = started.send(project);
            std::future::pending::<()>().await;
        })?;
        let timeout = Duration::from_secs(5);
        assert_eq!(runs.recv_timeout(timeout)?, Path::new("first"));
        worker.update(Path::new("first"), false);
        worker.update(Path::new("first"), true);
        worker.update(Path::new("second"), true);
        assert_eq!(runs.recv_timeout(timeout)?, Path::new("second"));
        drops.try_recv()?;
        drop(worker);
        drops.try_recv()?;
        // Joining also releases the callback and its original sender.
        assert_eq!(runs.try_recv(), Err(mpsc::TryRecvError::Disconnected));
        Ok(())
    }
}
