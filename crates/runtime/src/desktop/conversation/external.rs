//! External agents share the desktop controller, never its native transcript or credentials.
use super::*;
use crate::{
    User,
    agents::{
        Controller,
        dsh::{Proposal, Task},
    },
    interface::Feed,
};
use ievolve_core::{AgentEvent, Check, Verdict};
use serde_json::{Value, json};
use std::{io, time::Duration};
mod comparison;
pub(super) use comparison::Comparisons;

#[cfg(test)]
mod tests;

pub(super) struct Launch {
    pub project: String,
    pub path: PathBuf,
    pub goal: String,
    pub who: ExecutorId,
    pub installation: String,
    pub context: Context,
    pub required: Vec<Check>,
    pub optional: Vec<Check>,
}

struct Owner {
    journal: Session,
    progress: crate::agents::progress::ProgressStream,
    feed: Feed,
    dialog: crate::desktop::prompts::Dialog,
    control: Control,
    context: Context,
    agent: ExecutorId,
}

impl Controller for Owner {
    fn selection(&self) -> Option<&Context> {
        Some(&self.context)
    }
    fn cancelled(&self) -> bool {
        self.control.cancelled()
    }

    fn approve(&mut self, detail: &Value) -> bool {
        if self.cancelled() {
            return false;
        }
        let Ok(request) = serde_json::to_string(detail) else {
            return false;
        };
        if request.len() > 1024 * 1024 {
            return false;
        }
        let prompt = AgentEvent::ApprovalRequested {
            request: format!("{} {request}", self.agent.key()),
            effects: vec![],
        };
        // A redacted request could mean a different action. Fail closed.
        let Ok(prompt) = self.feed.mask(prompt) else {
            return false;
        };
        self.dialog
            .approve(&prompt, Default::default())
            .is_ok_and(|reply| reply.is_some_and(|reply| reply.allows()))
            && !self.cancelled()
    }

    fn progress(&mut self, update: &Value) {
        if self.cancelled() {
            return;
        }
        if let Some(event) = self.progress.observe(update)
            && self.emit(event).is_err()
        {
            self.control.cancel();
        }
    }
}

impl Owner {
    fn emit(&mut self, event: AgentEvent) -> io::Result<()> {
        let event = self.feed.mask(event).map_err(io::Error::other)?;
        self.journal
            .record_event(&event)
            .map_err(io::Error::other)?;
        Ok(())
    }

    fn record_result(&mut self, proposal: &Proposal) -> io::Result<()> {
        for event in proposal.pack_events() {
            self.emit(AgentEvent::Pack(event.clone()))?;
        }
        let results = proposal.verification_results();
        for result in &results {
            let AgentEvent::Checked(result) = self
                .feed
                .mask(AgentEvent::Checked(result.clone()))
                .map_err(io::Error::other)?
            else {
                return Err(io::Error::other("Invalid check"));
            };
            self.journal
                .record_check(&result)
                .map_err(io::Error::other)?;
            self.emit(AgentEvent::Checked(result))?;
        }
        let changed = proposal
            .preview()
            .map(|(path, _, _)| path.to_owned())
            .collect::<Vec<_>>();
        self.emit(AgentEvent::Publication(ievolve_core::Publication {
            pending: changed.clone(),
            ..Default::default()
        }))?;
        self.emit(AgentEvent::Summary {
            changed,
            checks: results,
            verdict: proposal.verdict(),
        })?;
        self.emit(AgentEvent::Notice(format!(
            "{} · {} · {}",
            self.agent.key(),
            proposal.id,
            proposal.attempt().stop
        )))?;
        Ok(())
    }

    fn complete(&mut self, access: &CloudAccess, mut proposal: Proposal) -> io::Result<bool> {
        proposal.stop_if_needed(self.cancelled());
        self.journal
            .desktop_agent(self.agent.key(), Some(proposal.id.clone()))
            .map_err(io::Error::other)?;
        self.record_result(&proposal)?;
        let revised = proposal.depends_on_changed_tests();
        if proposal.verdict() != Verdict::Passed && !revised {
            self.journal
                .desktop_failure("worker_stopped")
                .map_err(io::Error::other)?;
            return Ok(false);
        }
        if self.cancelled() || proposal.expired() {
            return Ok(false);
        }
        if proposal.preview().next().is_none() {
            return Ok(true);
        }
        let review = publication(&proposal);
        if self.approve(&review) {
            let applied = proposal
                .preview()
                .map(|(path, _, _)| path.to_owned())
                .collect();
            let id = proposal.id.clone();
            let project = proposal.project_path().to_path_buf();
            let result = if revised {
                proposal.accept_changed_cancellable(access, || self.cancelled())
            } else {
                proposal.accept_cancellable(access, || self.cancelled())
            };
            if result.is_err() {
                if let Ok(Some(status)) = access.agent_publication(&project, &id) {
                    self.emit(AgentEvent::Publication(status))?;
                }
                let reason = if self.cancelled() {
                    "interrupted"
                } else {
                    "publish_conflict"
                };
                self.journal
                    .desktop_failure(reason)
                    .map_err(io::Error::other)?;
                return Ok(false);
            }
            self.emit(AgentEvent::Publication(ievolve_core::Publication {
                applied,
                revised,
                ..Default::default()
            }))?;
            self.emit(AgentEvent::Notice("Proposal applied".into()))?;
        } else {
            self.emit(AgentEvent::Notice("Proposal left unapplied".into()))?;
            if revised {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn publication(proposal: &Proposal) -> Value {
    let changes = proposal
        .preview()
        .map(|(path, before, after)| json!({"path":path,"before":before,"after":after}))
        .collect::<Vec<_>>();
    let tests = &proposal.tests;
    json!({
        "action": if proposal.depends_on_changed_tests() {
            "The original requirement failed. Adopt the changed specification and rerun every check before applying these exact changes? The original result remains failed."
        } else { "Apply this verified proposal to the project" },
        "receipt":proposal.id,"changes":changes,
        "tests":{"changed":tests.changed,"added":tests.added,"helpers":tests.added_helpers,"review":tests.review},
        "results":proposal.results,"changed_results":proposal.changed_results,
    })
}

impl Desktop {
    pub(super) fn external(&self, launch: Launch) -> Result<ActionResult> {
        let who = launch.who;
        self.launch_worker(launch, move |client, path, task, owner| match who {
            ExecutorId::Dsh => client.local_dsh(path, task, owner),
            ExecutorId::Codex => client.codex(path, task, owner, 4),
            ExecutorId::Pi => client.local_pi(path, task, owner),
            _ => Err(io::Error::other("Unknown agent")),
        })
    }

    fn launch_worker(
        &self,
        launch: Launch,
        run: impl FnOnce(&CloudAccess, &Path, Task<'_>, &mut Owner) -> io::Result<Proposal>
        + Send
        + 'static,
    ) -> Result<ActionResult> {
        let Launch {
            project,
            path,
            goal,
            who,
            installation,
            context,
            required,
            optional,
        } = launch;
        let client = self.access.clone();
        let root = client
            .consent
            .state_root(&path, true)
            .map_err(|_| refused("session_failed"))?;
        if who == ExecutorId::Codex
            && !client
                .has_key()
                .map_err(|_| refused("credential_unavailable"))?
        {
            return Err(refused("credential_unavailable"));
        }
        let key = match client.credentials.redaction_key() {
            Ok(key) => key,
            Err(ievolve_store::credentials::CredentialError::Missing)
                if who != ExecutorId::Codex =>
            {
                "".into()
            }
            Err(_) => return Err(refused("credential_unavailable")),
        };
        if redact(&goal, &key) != goal {
            return Err(refused("invalid_goal"));
        }
        let mut journal = Session::open(&root, &*client.credentials, None).map_err(reason)?;
        let lease = client.control_for(&root, journal.id()).map_err(reason)?;
        let id = format!("{project}-{}", journal.id());
        journal.desktop_agent(who.key(), None).map_err(reason)?;
        journal.display_input(goal.clone()).map_err(reason)?;
        journal
            .configure_checks(&required, &optional, &[])
            .map_err(reason)?;
        let checks = journal.checks().to_vec();
        journal
            .record_event(&AgentEvent::Acceptance(checks.clone()))
            .map_err(reason)?;
        let control = Control::default();
        let dialog = self
            .tasks
            .prompts
            .dialog(&id, who.key(), control.clone(), false);
        self.tasks
            .live
            .lock()
            .map_err(|_| refused("session_failed"))?
            .insert(
                id.clone(),
                Live {
                    exclusive: true,
                    client: client.clone(),
                    control: control.clone(),
                },
            );
        let running = Running {
            finished: false,
            id: id.clone(),
            tasks: self.tasks.clone(),
        };
        let observer = self.clone();
        std::thread::Builder::new()
            .name("desktop-agent".into())
            .spawn(move || {
                let _running = running;
                let _lease = lease;
                let mut owner = Owner {
                    journal,
                    progress: Default::default(),
                    feed: Feed::new(key),
                    dialog,
                    control,
                    context,
                    agent: who,
                };
                let task = Task {
                    installation: &installation,
                    goal: &goal,
                    limit: Duration::from_secs(180),
                    checks,
                };
                let result = run(&client, &path, task, &mut owner)
                    .and_then(|proposal| owner.complete(&client, proposal));
                if result.is_err() {
                    let _ = owner.journal.desktop_failure("worker_unavailable");
                }
                observer.outcome(&_running.id, result.unwrap_or(false), &owner.control);
            })
            .map_err(|_| refused("runtime_unavailable"))?;
        Ok(ActionResult::Done { session: Some(id) })
    }
}

impl Desktop {
    pub(super) fn recover_worker(
        &self,
        client: CloudAccess,
        path: PathBuf,
        id: &str,
        history: &ievolve_supervisor::Transcript,
        choice: crate::desktop::TaskRemedy,
    ) -> Result<ActionResult> {
        use crate::{agents::dsh::Recovery, desktop::TaskRemedy};
        let (_, session) = route(id)?;
        let receipt = history
            .receipt
            .clone()
            .ok_or_else(|| refused("session_missing"))?;
        let root = client
            .consent
            .state_root(&path, false)
            .map_err(|_| refused("session_missing"))?;
        let mut journal =
            Session::open(&root, &*client.credentials, Some(session)).map_err(reason)?;
        if choice == TaskRemedy::Discard {
            // End the desktop workflow. Keep the original receipt and encrypted audit trail.
            journal
                .desktop_agent(history.agent.as_deref().unwrap_or("native"), None)
                .map_err(reason)?;
            journal
                .record_event(&AgentEvent::Notice(
                    "Recovery set aside. No changes applied.".into(),
                ))
                .map_err(reason)?;
            return Ok(done());
        }
        let mode = match choice {
            TaskRemedy::Continue => Recovery::Continue,
            TaskRemedy::Restart => Recovery::Restart,
            _ => return Ok(ActionResult::Stale),
        };
        let key = match client.credentials.redaction_key() {
            Ok(key) => key,
            Err(ievolve_store::credentials::CredentialError::Missing) => "".into(),
            Err(_) => return Err(refused("credential_unavailable")),
        };
        let control = Control::default();
        let dialog = self
            .tasks
            .prompts
            .dialog(id, "iEvolve", control.clone(), false);
        journal
            .record_event(&AgentEvent::Notice("Requested local recovery".into()))
            .map_err(reason)?;
        self.tasks
            .live
            .lock()
            .map_err(|_| refused("session_failed"))?
            .insert(
                id.into(),
                Live {
                    exclusive: true,
                    client: client.clone(),
                    control: control.clone(),
                },
            );
        let running = Running {
            id: id.into(),
            finished: false,
            tasks: self.tasks.clone(),
        };
        let observer = self.clone();
        std::thread::Builder::new()
            .name("desktop-recovery".into())
            .spawn(move || {
                let _running = running;
                let mut owner = Owner {
                    journal,
                    progress: Default::default(),
                    feed: Feed::new(key),
                    dialog,
                    control,
                    context: Default::default(),
                    agent: ExecutorId::Native,
                };
                let succeeded = match client.recover_agent(&path, &receipt, mode, None, &mut owner)
                {
                    Ok(proposal) => {
                        let published = owner.complete(&client, proposal);
                        if published.is_err() {
                            let _ = owner.journal.desktop_failure("worker_unavailable");
                        }
                        published.unwrap_or(false)
                    }
                    Err(_) => {
                        let _ = owner.journal.desktop_failure("worker_stopped");
                        false
                    }
                };
                observer.outcome(&_running.id, succeeded, &owner.control);
            })
            .map_err(|_| refused("runtime_unavailable"))?;
        Ok(done())
    }
}
