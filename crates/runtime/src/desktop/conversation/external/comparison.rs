//! Keep independently verified proposals in the host. The renderer can name one
//! candidate, but it never supplies project changes or authorizes publication.
use super::*;
use crate::agents::dsh::ComparisonBase;
use crate::desktop::{
    CheckOutcome, ComparisonChange, ComparisonPhase, ComparisonResult, ComparisonRun,
    ComparisonView, SessionItem, prompts::Dialog,
};
use plan::{Plan, Worker};
use secrecy::SecretString;
use std::sync::RwLock;
mod plan;
mod runner;
#[cfg(test)]
mod tests;

struct Entry {
    publication: Arc<RwLock<()>>,
    view: ComparisonRun,
    control: Control,
    prompt: String,
    choices: Vec<(ExecutorId, Proposal)>,
}

#[derive(Clone, Default)]
pub(in crate::desktop::conversation) struct Comparisons(Arc<Mutex<HashMap<String, Entry>>>);
impl Comparisons {
    pub(in crate::desktop::conversation) fn active(
        &self,
    ) -> Result<Vec<(String, String, Control)>> {
        Ok(self
            .lock()?
            .values()
            .filter(|e| {
                matches!(
                    e.view.phase,
                    ComparisonPhase::Running | ComparisonPhase::Applying
                )
            })
            .map(|e| (e.view.id.clone(), e.prompt.clone(), e.control.clone()))
            .collect())
    }

    pub(in crate::desktop::conversation) fn contains(&self, project: &str) -> bool {
        self.0.lock().map_or(true, |m| m.contains_key(project))
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, HashMap<String, Entry>>> {
        self.0.lock().map_err(|_| refused("session_failed"))
    }

    fn update(&self, project: &str, id: &str, change: impl FnOnce(&mut Entry)) -> Result<()> {
        let mut entries = self.lock()?;
        let entry = entries
            .get_mut(project)
            .filter(|e| e.view.id == id)
            .ok_or_else(|| refused("session_missing"))?;
        change(entry);
        Ok(())
    }
}

fn credential(access: &CloudAccess) -> Result<SecretString> {
    match access.credentials.redaction_key() {
        Ok(key) => Ok(key),
        Err(ievolve_store::credentials::CredentialError::Missing) => Ok("".into()),
        Err(_) => Err(refused("credential_unavailable")),
    }
}

fn confirm(dialog: &Dialog, key: &SecretString, body: Value) -> bool {
    let Ok(request) = serde_json::to_string(&body) else {
        return false;
    };
    if request.len() > 1024 * 1024 || redact(&request, key) != request {
        return false;
    }
    let prompt = AgentEvent::ApprovalRequested {
        request,
        effects: vec![],
    };
    dialog
        .approve(&prompt, Default::default())
        .is_ok_and(|reply| reply.is_some_and(|reply| reply.allows()))
}

impl Desktop {
    pub fn comparison(&self, project: &str) -> Result<Snapshot<ComparisonView>> {
        let path = self.access.recent_project(project).map_err(reason)?;
        let current = self.tasks.comparisons.lock()?.get(project).map(|entry| {
            (
                entry.view.clone(),
                entry.prompt.clone(),
                entry.publication.clone(),
            )
        });
        let data = if let Some((mut run, prompt, publication)) = current {
            // Polling can race the next journal or the publisher opening the
            // catalog. Keep the view pending until visibility can be checked.
            let snapshot = match publication.try_read() {
                Ok(guard) => Some(guard),
                Err(std::sync::TryLockError::WouldBlock) => {
                    run.phase = ComparisonPhase::Applying;
                    None
                }
                Err(_) => return Err(refused("session_failed")),
            };
            if run.phase == ComparisonPhase::Running || snapshot.is_none() {
                run.results.clear();
            }
            for row in &run.results {
                let (_, id) = route(&row.session)?;
                self.access.session_pages(&path, id).map_err(reason)?;
            }
            run.prompt = match snapshot
                .as_ref()
                .and_then(|_| self.tasks.prompts.current(&prompt))
            {
                Some(SessionItem::Approval { request }) => Some(request),
                _ => None,
            };
            // Do not expose a cached preview after the credential changes.
            let wire = serde_json::to_string(&run).map_err(|_| refused("invalid_preview"))?;
            if redact(&wire, &credential(&self.access)?) != wire {
                return Err(refused("invalid_preview"));
            }
            ComparisonView {
                run: Some(run),
                executors: vec![],
                criteria: vec![],
                revision: String::new(),
            }
        } else {
            plan::view(self, project, &path)?
        };
        self.access.recent_project(project).map_err(reason)?;
        Ok(Snapshot {
            seq: Sequence::try_from(0).map_err(refused)?,
            data,
        })
    }

    pub(in crate::desktop) fn end_comparison(
        &self,
        project: &str,
        run: &str,
    ) -> Result<ActionResult> {
        let mut entries = self.tasks.comparisons.lock()?;
        let Some(entry) = entries.get(project).filter(|e| e.view.id == run) else {
            return Ok(ActionResult::Stale);
        };
        match entry.view.phase {
            ComparisonPhase::Running => entry.control.cancel(),
            ComparisonPhase::Applying => return Ok(ActionResult::Stale),
            _ => {
                entries.remove(project);
            }
        }
        Ok(ActionResult::Done { session: None })
    }

    pub(in crate::desktop) fn select_result(
        &self,
        project: &str,
        run: &str,
        who: ExecutorId,
    ) -> Result<ActionResult> {
        let path = self.access.recent_project(project).map_err(reason)?;
        let mut entries = self.tasks.comparisons.lock()?;
        let Some(entry) = entries
            .get_mut(project)
            .filter(|e| e.view.id == run && e.view.phase == ComparisonPhase::Ready)
        else {
            return Ok(ActionResult::Stale);
        };
        let Some(index) = entry.choices.iter().position(|(agent, _)| *agent == who) else {
            return Ok(ActionResult::Stale);
        };
        let Some(result) = entry
            .view
            .results
            .iter()
            .find(|r| r.who == who && r.eligible)
        else {
            return Ok(ActionResult::Stale);
        };
        let session = result.session.clone();
        let (_, id) = route(&session)?;
        self.access.session_pages(&path, id).map_err(reason)?;
        if entry.control.cancelled() || entry.choices[index].1.expired() {
            return Ok(ActionResult::Stale);
        }
        let (_, proposal) = entry.choices.swap_remove(index);
        let mut review = publication(&proposal);
        review["executor"] = json!(who);
        review["goal"] = json!(entry.view.goal);
        review["comparison"] = json!(run);
        let dialog = self
            .tasks
            .prompts
            .dialog(run, who.key(), entry.control.clone(), false);
        entry.view.phase = ComparisonPhase::Applying;
        let publication = entry.publication.clone();
        let control = entry.control.clone();
        entry.prompt = run.into();
        let desktop = self.clone();
        let project = project.to_owned();
        let run = run.to_owned();
        let spawned = std::thread::Builder::new()
            .name("desktop-publication".into())
            .spawn(move || {
                let accepted =
                    credential(&desktop.access).is_ok_and(|key| confirm(&dialog, &key, review));
                if !accepted {
                    let _ = desktop.tasks.comparisons.update(&project, &run, |entry| {
                        entry.view.phase = ComparisonPhase::Ready;
                        entry.choices.push((who, proposal));
                    });
                    return;
                }
                // Never hold a publication lock while waiting for an answer.
                let paths = proposal
                    .preview()
                    .map(|(path, _, _)| path.to_owned())
                    .collect();
                // Readers must see the selected journal and the filesystem
                // change together. Session::open briefly owns the catalog, too.
                let publishing = publication.write().ok();
                let applied = publishing.is_some()
                    && desktop
                        .access
                        .recent_project(&project)
                        .is_ok_and(|p| p == path)
                    && route(&session)
                        .is_ok_and(|(_, id)| desktop.access.session_pages(&path, id).is_ok())
                    && proposal
                        .accept_cancellable(&desktop.access, || control.cancelled())
                        .is_ok();
                let recorded = if applied {
                    // Record the outcome on the selected journal only. A log
                    // failure cannot turn a completed publication into a retry.
                    let recorded = (|| -> Result<()> {
                        let (_, id) = route(&session)?;
                        let root = desktop
                            .access
                            .consent
                            .state_root(&path, false)
                            .map_err(|_| refused("session_missing"))?;
                        let mut journal =
                            Session::open(&root, &*desktop.access.credentials, Some(id))
                                .map_err(reason)?;
                        let event = AgentEvent::Publication(ievolve_core::Publication {
                            applied: paths,
                            ..Default::default()
                        });
                        let event = Feed::new(credential(&desktop.access)?)
                            .mask(event)
                            .map_err(reason)?;
                        journal.record_event(&event).map_err(reason)?;
                        Ok(())
                    })();
                    recorded.is_ok()
                } else {
                    false
                };
                let _ = desktop.tasks.comparisons.update(&project, &run, |entry| {
                    entry.choices.clear();
                    entry.view.selected = applied.then_some(who);
                    entry.view.phase = if applied {
                        ComparisonPhase::Applied
                    } else {
                        ComparisonPhase::Conflict
                    };
                });
                drop(publishing);
                desktop.report(
                    &run,
                    if applied && recorded {
                        tray::TaskEvent::Finished
                    } else {
                        tray::TaskEvent::Failed
                    },
                );
            });
        if spawned.is_err() {
            entry.view.phase = ComparisonPhase::Insufficient;
            entry.choices.clear();
            return Err(refused("runtime_unavailable"));
        }
        Ok(ActionResult::Done { session: None })
    }
}
