//! Only the desktop's own live controllers belong to the tray.
use super::*;
use crate::desktop::{Status, UserPreferences};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TrayTask {
    pub id: String,
    pub project: String,
    pub name: String,
    pub comparison: bool,
    pub status: Status,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskEvent {
    Approval,
    Finished,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub project: String,
    pub event: TaskEvent,
}

impl TaskEvent {
    fn enabled(self, settings: &UserPreferences) -> bool {
        match self {
            Self::Approval => settings.notify_approval,
            Self::Finished => settings.notify_completion,
            Self::Failed => settings.notify_failure,
        }
    }
}

fn project_label(access: &CloudAccess, project: &str) -> String {
    let name = access
        .recent_project(project)
        .ok()
        .and_then(|p| p.file_name()?.to_str().map(str::to_owned));
    name.filter(|n| {
        n.chars().count() <= 64
            && n.chars().all(|c| c.is_alphanumeric() || "-_. ".contains(c))
            && redact(n, &"".into()) == *n
    })
    .unwrap_or_else(|| "iEvolve".into())
}

impl Desktop {
    pub fn with_notifications(
        mut self,
        sink: impl Fn(Notification) + Send + Sync + 'static,
    ) -> Self {
        self.tasks.notify = Some(Arc::new(sink));
        let observer = self.clone();
        self.tasks.prompts.task_approval =
            Some(Arc::new(move |id| observer.report(id, TaskEvent::Approval)));
        self
    }

    pub(super) fn outcome(&self, id: &str, success: bool, control: &Control) {
        if !control.cancelled() {
            self.report(
                id,
                if success {
                    TaskEvent::Finished
                } else {
                    TaskEvent::Failed
                },
            );
        }
    }

    pub(super) fn report(&self, id: &str, event: TaskEvent) {
        if let Some(send) = &self.tasks.notify
            && self.access.preferences().is_ok_and(|p| event.enabled(&p))
        {
            let project = id
                .strip_prefix("knowledge-")
                .or_else(|| id.split_once('-').map(|(project, _)| project))
                .unwrap_or_default();
            send(Notification {
                project: project_label(&self.access, project),
                event,
            });
        }
    }

    // Take the controller snapshot before consulting project storage or waiting
    // for a native decision. Never hold the live map over either operation.
    fn active(&self) -> Result<Vec<(String, String, Control)>> {
        let mut rows = self.tasks.comparisons.active()?;
        {
            let live = self
                .tasks
                .live
                .lock()
                .map_err(|_| refused("session_failed"))?;
            rows.extend(
                live.iter()
                    .map(|(id, task)| (id.clone(), id.clone(), task.control.clone())),
            );
        }
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(rows)
    }

    pub fn tray(&self) -> Result<Snapshot<Vec<TrayTask>>> {
        let mut data = vec![];
        for (id, prompt, _) in self.active()? {
            let (project, session) = id
                .split_once('-')
                .ok_or_else(|| refused("session_failed"))?;
            let waiting = self.tasks.prompts.waiting(&prompt);
            let comparison = session.starts_with("comparison-");
            data.push(TrayTask {
                project: project_label(&self.access, project),
                name: session.to_owned(),
                comparison,
                id: if waiting { prompt } else { id },
                status: if waiting { Status::Ask } else { Status::Now },
            });
        }
        Ok(Snapshot {
            seq: Sequence::try_from(0).map_err(refused)?,
            data,
        })
    }

    /// The caller holds the shell's dispatch gate through the decision and exit.
    /// Cancellation keeps queued messages and existing journals intact.
    pub fn stop_for_exit(&self, confirm: impl FnOnce(&[TrayTask]) -> bool) -> Result<bool> {
        let active = self.active()?;
        if active.is_empty() {
            return Ok(true);
        }
        let tasks = self.tray()?.data;
        if !tasks.is_empty() && !confirm(&tasks) {
            return Ok(false);
        }
        let current = self.active()?;
        if current
            .iter()
            .any(|(id, _, _)| !active.iter().any(|(seen, _, _)| seen == id))
        {
            return Ok(false);
        }
        // A native queue may already have advanced to its next turn. Cancel
        // under the live map lock so the controller cannot be swapped here.
        for (_, _, control) in current {
            control.cancel();
        }
        {
            let live = self
                .tasks
                .live
                .lock()
                .map_err(|_| refused("session_failed"))?;
            for (id, task) in live.iter() {
                if active.iter().any(|(seen, _, _)| seen == id) {
                    task.control.cancel();
                }
            }
        }
        let start = std::time::Instant::now();
        while !self.active()?.is_empty() {
            if start.elapsed() > std::time::Duration::from_secs(15) {
                return Err(refused("session_busy"));
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decisions_and_failures_reveal_no_content_and_obey_current_preferences()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let access = crate::desktop::test_client(dir.path());
        let project = dir.path().join("shop");
        std::fs::create_dir(&project)?;
        let key = access.remember_project(&project)?;
        let (tx, rx) = std::sync::mpsc::channel();
        let desktop = Desktop::new(access).with_notifications(move |n| {
            let _ = tx.send(n);
        });
        let prompts = desktop.tasks.prompts.clone();
        let id = format!("knowledge-{key}");
        let dialog = prompts.dialog(&id, "Do not disclose", Control::default(), false);
        let join = std::thread::spawn(move || dialog.review("Review?", "secret command"));
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(2))?,
            Notification {
                project: "shop".into(),
                event: TaskEvent::Approval
            }
        );
        let pending = prompts.approval().ok_or("missing")?;
        prompts.approve(&id, &pending.id, &pending.digest, false);
        assert!(!join.join().map_err(|_| "panic")??);
        desktop.report(&id, TaskEvent::Failed);
        assert_eq!(
            rx.try_recv()?,
            Notification {
                project: "shop".into(),
                event: TaskEvent::Failed
            }
        );
        let prefs = desktop.preferences()?.data;
        let values = UserPreferences {
            notify_approval: false,
            notify_failure: false,
            notify_completion: false,
            ..prefs.values
        };
        assert!(matches!(
            desktop.act(crate::desktop::Action::Configure {
                revision: prefs.revision,
                values
            }),
            ActionResult::Done { .. }
        ));
        for e in [TaskEvent::Approval, TaskEvent::Failed, TaskEvent::Finished] {
            desktop.report(&id, e);
        }
        assert!(rx.try_recv().is_err());
        Ok(())
    }
}
