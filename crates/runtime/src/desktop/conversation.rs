//! Local context selection and native desktop tasks. The shell supplies a
//! registered project ID and exclusions, never a path, grant or command.
use super::{
    ActionResult, CarriedItem, CarriedKind, Desktop, GrantMode, HomeArgs, Preflight, Selection,
    Sequence, Snapshot,
    client::{reason, refused},
};
use crate::{Control, Refusal, SessionOptions, control::Context, memory::store_error};
use ievolve_store::{
    memory::{Audience, Recall},
    redact::redact,
};
use ievolve_supervisor::Session;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

type Result<T> = std::result::Result<T, Refusal>;

#[derive(Clone, Default)]
pub(super) struct Tasks {
    live: Arc<Mutex<HashMap<String, Control>>>,
    #[cfg(test)]
    recording: Option<Option<PathBuf>>,
}

impl Tasks {
    pub(super) fn running(&self, id: &str) -> bool {
        self.live.lock().is_ok_and(|list| list.contains_key(id))
    }

    pub(super) fn working_in(&self, project: &str) -> bool {
        self.live
            .lock()
            .is_ok_and(|list| list.keys().any(|key| key.starts_with(project)))
    }
}

struct Running {
    id: String,
    tasks: Tasks,
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Ok(mut tasks) = self.tasks.live.lock() {
            tasks.remove(&self.id);
        }
    }
}

struct Preview {
    view: Preflight,
    context: Context,
}

impl Desktop {
    fn preview(&self, project: &Path, id: &str, text: &str, omit: &[String]) -> Result<Preview> {
        let model = self.access.selection.clone().unwrap_or_default();
        let mut context = Context::default();
        let mut view = Preflight {
            sample: String::new(),
            model: Some(model.model.clone()),
            revision: None,
            carried: vec![],
            criteria: vec![],
        };
        if model.local() || self.access.check_consent(project) {
            let store = self.access.project_store(project).map_err(reason)?;
            let key = self.access.memory_key(&store).map_err(reason)?;
            let audience = if model.local() {
                Audience::Local
            } else {
                Audience::Cloud
            };
            let invalid = |e| reason(store_error(e));
            if store.offer_memory_tools(audience).map_err(invalid)? {
                let mut entries = Vec::new();
                for due in store.due_todos().map_err(invalid)? {
                    entries.extend(store.usable_memory(due.id, audience).map_err(invalid)?);
                }
                let due = entries.iter().map(|e| e.id).collect::<Vec<_>>();
                entries.extend(
                    store
                        .recall(text, audience, Recall::Start, &due)
                        .map_err(invalid)?,
                );
                for entry in entries.into_iter().take(20) {
                    let choice = format!("memory-{}", entry.id);
                    if !omit.contains(&choice) {
                        context.memory.push(entry.id);
                    }
                    view.carried.push(CarriedItem {
                        choice: Some(choice),
                        kind: CarriedKind::Mem,
                        text: redact(&entry.draft.text, &key),
                        note: redact(
                            &format!(
                                "M{} · {} · {}",
                                entry.id, entry.draft.topic, entry.draft.scope
                            ),
                            &key,
                        ),
                        local: Some(entry.sharing != "allowed"),
                    });
                }
            }
            #[cfg(feature = "learning")]
            for version in store.active_packs().map_err(invalid)? {
                let Some(grant) = store.approved_id(&version).map_err(invalid)? else {
                    continue;
                };
                let choice = format!(
                    "pack-{}",
                    hex::encode(Sha256::digest(format!(
                        "{}-{}-{grant}",
                        version.id, version.content_sha
                    )))
                );
                if !omit.contains(&choice) {
                    context.packs.push((
                        version.id.clone(),
                        version.version,
                        version.content_sha,
                        grant,
                    ));
                }
                view.carried.push(CarriedItem {
                    choice: Some(choice),
                    kind: CarriedKind::Pack,
                    text: redact(&version.title, &key),
                    note: redact(
                        &format!(
                            "{} v{} · benefit {}",
                            version.id, version.version, version.effect_claim
                        ),
                        &key,
                    ),
                    local: None,
                });
            }
        }
        let body = serde_json::to_vec(&(id, text, &model.effort, &view))
            .map_err(|_| refused("invalid_preview"))?;
        view.revision = Some(hex::encode(Sha256::digest(body)));
        Ok(Preview { view, context })
    }

    pub fn home(&self, args: HomeArgs) -> Result<Snapshot<Preflight>> {
        if !matches!(args.mode, None | Some(GrantMode::Read)) {
            return Err(refused("invalid_mode"));
        }
        let id = args.project.ok_or_else(|| refused("project_missing"))?;
        let path = self.access.recent_project(&id).map_err(reason)?;
        let preview = self.preview(&path, &id, &args.text.unwrap_or_default(), &[])?;
        Ok(Snapshot {
            seq: Sequence::try_from(0).map_err(refused)?,
            data: preview.view,
        })
    }

    #[cfg(test)]
    pub(crate) fn example(&mut self, record: Option<PathBuf>) {
        self.tasks.recording = Some(record);
    }

    pub(super) fn start(
        &self,
        project: String,
        text: String,
        selection: Selection,
    ) -> Result<ActionResult> {
        if text.trim().is_empty() || text.len() > 128 * 1024 {
            return Err(refused("invalid_goal"));
        }
        let path = self.access.recent_project(&project).map_err(reason)?;
        let model = self.access.selection.clone().unwrap_or_default();
        if !model.local() && !self.access.check_consent(&path) {
            return Err(refused("project_consent_required"));
        }
        let Preview { view, context } = self.preview(&path, &project, &text, &selection.omit)?;
        if view.revision.as_ref() != Some(&selection.revision)
            || !selection
                .omit
                .iter()
                .all(|key| view.carried.iter().any(|c| c.choice.as_ref() == Some(key)))
        {
            return Ok(ActionResult::Stale);
        }
        let key = self
            .access
            .redaction(&model)
            .get(crate::access::NAME)
            .map_err(|_| refused("credential_unavailable"))?;
        let (client, id) = self.access.claim(&path, None).map_err(reason)?;
        let root = client
            .consent
            .state_root(&path, false)
            .map_err(|_| refused("session_missing"))?;
        let mut journal = Session::open(&root, &*client.credentials, Some(&id)).map_err(reason)?;
        journal.display_input(redact(&text, &key)).map_err(reason)?;
        drop(journal);
        let route = format!("{project}-{id}");
        let mut control = Control::default();
        control.context = Some(Arc::new(context));
        self.tasks
            .live
            .lock()
            .map_err(|_| refused("session_failed"))?
            .insert(route.clone(), control.clone());
        let running = Running {
            id: route.clone(),
            tasks: self.tasks.clone(),
        };
        #[cfg(test)]
        let limits = if self.tasks.recording.is_some() {
            crate::Limits {
                turns: 3,
                tokens: 32_000,
                seconds: 90,
                usd_micros: 250_000,
            }
        } else {
            crate::DEFAULT_LIMITS
        };
        #[cfg(not(test))]
        let limits = crate::DEFAULT_LIMITS;
        #[cfg(test)]
        let record = self.tasks.recording.clone().flatten();
        #[cfg(not(test))]
        let record: Option<PathBuf> = None;
        std::thread::Builder::new()
            .name("desktop-session".into())
            .spawn(move || {
                let _running = running;
                let task = crate::Action::Run {
                    goal: &text,
                    options: SessionOptions {
                        id: Some(&id),
                        limits,
                        record: record.as_deref(),
                        mode: crate::PermissionMode::ReadOnly,
                        writes: crate::Writes::Disabled,
                        checks: vec![],
                        remove_checks: vec![],
                        plan: false,
                        approve_plan: false,
                        user: None,
                    },
                };
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| refused("runtime_unavailable"))
                    .and_then(|runtime| {
                        runtime.block_on(client.act_controlled(&path, task, control, |_| Ok(())))
                    });
                if let Err(error) = result
                    && let Ok(mut journal) = Session::open(&root, &*client.credentials, Some(&id))
                {
                    let _ = journal.record_event(&ievolve_core::AgentEvent::Notice(format!(
                        "Task stopped ({})",
                        redact(&error.code, &key)
                    )));
                }
                drop(client);
            })
            .map_err(|_| refused("runtime_unavailable"))?;
        Ok(ActionResult::Done {
            session: Some(route),
        })
    }
}
