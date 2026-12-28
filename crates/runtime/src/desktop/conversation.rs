//! Local context selection and native desktop tasks. The shell supplies a
//! registered project ID and exclusions, never a path, grant or command.
use super::{
    ActionResult, CarriedItem, CarriedKind, Desktop, GrantMode, HomeArgs, Preflight, Selection,
    Sequence, Snapshot,
    client::{reason, refused, route},
};
use crate::{
    CloudAccess, Control, Refusal, SessionOptions, Submission, control::Context,
    memory::store_error,
};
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
    live: Arc<Mutex<HashMap<String, Live>>>,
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

struct Live {
    client: CloudAccess,
    control: Control,
}

struct Running {
    finished: bool,
    id: String,
    tasks: Tasks,
}

impl Drop for Running {
    fn drop(&mut self) {
        if !self.finished
            && let Ok(mut tasks) = self.tasks.live.lock()
        {
            tasks.remove(&self.id);
        }
    }
}

struct Preview {
    view: Preflight,
    context: Context,
    required: Vec<ievolve_core::Check>,
    optional: Vec<ievolve_core::Check>,
}

impl Desktop {
    fn preview(&self, project: &Path, id: &str, text: &str, omit: &[String]) -> Result<Preview> {
        let model = self.access.selection.clone().unwrap_or_default();
        let mut context = Context::default();
        let mut required = Vec::new();
        let mut optional = Vec::new();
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
            required = crate::verification::configured(project, true, &[], &key).map_err(reason)?;
            for check in &required {
                view.criteria.push(super::PreflightCriterion {
                    choice: None,
                    name: check.requirement.clone(),
                    how: check.command.clone(),
                    from: crate::verification::CONFIG.into(),
                    mark: super::PreflightMark::Folder,
                });
            }
            let hooks = crate::hooks::load(self.access.consent.config_root(), project, &key)
                .map_err(reason)?;
            for check in hooks.optional_checks() {
                if required.iter().any(|c| c.requirement == check.requirement) {
                    continue;
                }
                let choice = format!("check-{}", check.requirement);
                view.criteria.push(super::PreflightCriterion {
                    choice: Some(choice.clone()),
                    name: check.requirement.clone(),
                    how: check.command.clone(),
                    from: "hooks.json".into(),
                    mark: super::PreflightMark::You,
                });
                if !omit.contains(&choice) {
                    optional.push(check);
                }
            }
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
        Ok(Preview {
            view,
            context,
            required,
            optional,
        })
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
        plan: bool,
    ) -> Result<ActionResult> {
        if text.trim().is_empty() || text.len() > 128 * 1024 {
            return Err(refused("invalid_goal"));
        }
        let path = self.access.recent_project(&project).map_err(reason)?;
        let model = self.access.selection.clone().unwrap_or_default();
        if !model.local() && !self.access.check_consent(&path) {
            return Err(refused("project_consent_required"));
        }
        let Preview {
            view,
            context,
            required,
            optional,
        } = self.preview(&path, &project, &text, &selection.omit)?;
        if view.revision.as_ref() != Some(&selection.revision)
            || !selection.omit.iter().all(|key| {
                view.carried.iter().any(|c| c.choice.as_ref() == Some(key))
                    || view.criteria.iter().any(|c| c.choice.as_ref() == Some(key))
            })
        {
            return Ok(ActionResult::Stale);
        }
        let (client, id) = self.access.claim(&path, None).map_err(reason)?;
        let task = Conversation {
            client,
            path,
            id,
            route: format!("{project}-"),
            scope: Arc::new(context),
        };
        // Record the reviewed requirements without enabling any commands.
        // A writable turn still reloads and validates the project file.
        if !required.is_empty() || !optional.is_empty() {
            task.journal()?
                .configure_checks(&required, &optional, &[])
                .map_err(reason)?;
        }
        self.launch(
            task,
            Submission {
                text,
                pasted: false,
            },
            Some(plan),
        )
    }

    fn resume(&self, key: &str) -> Result<Conversation> {
        let (project, id) = route(key)?;
        let path = self.access.recent_project(project).map_err(reason)?;
        let (client, _) = self.access.claim(&path, Some(id)).map_err(reason)?;
        let pages = client.session_pages(&path, id).map_err(reason)?;
        let scope = pages
            .transcript
            .scope
            .ok_or_else(|| refused("read_only_session"))?;
        let selection = client.session_model(&path, id).map_err(reason)?;
        Ok(Conversation {
            client: client.with_model(selection),
            path,
            id: id.into(),
            route: format!("{project}-"),
            scope: Arc::new(scope),
        })
    }

    fn launch(
        &self,
        task: Conversation,
        message: Submission,
        plan: Option<bool>,
    ) -> Result<ActionResult> {
        let key = task.key();
        task.save(&message, plan.is_some())?;
        let mut control = Control::default();
        control.context = Some(task.scope.clone());
        let live = Live {
            client: task.client.clone(),
            control: control.clone(),
        };
        self.tasks
            .live
            .lock()
            .map_err(|_| refused("session_failed"))?
            .insert(key.clone(), live);
        let running = Running {
            finished: false,
            id: key.clone(),
            tasks: self.tasks.clone(),
        };
        std::thread::Builder::new()
            .name("desktop-session".into())
            .spawn(move || {
                if let Err(error) = task.run(running, control, message, plan.unwrap_or(false)) {
                    task.failure(error);
                }
            })
            .map_err(|_| refused("runtime_unavailable"))?;
        Ok(ActionResult::Done { session: Some(key) })
    }

    pub(super) fn interrupt(&self, id: &str) -> Result<ActionResult> {
        let (project, session) = route(id)?;
        let path = self.access.recent_project(project).map_err(reason)?;
        let tasks = self
            .tasks
            .live
            .lock()
            .map_err(|_| refused("session_failed"))?;
        let Some(live) = tasks.get(id) else {
            return Ok(ActionResult::Stale);
        };
        live.control.cancel();
        live.client
            .replace_pending(&path, session, &[])
            .map_err(reason)?;
        Ok(done())
    }

    pub(super) fn undo(&self, id: &str, message: u32, after: Sequence) -> Result<ActionResult> {
        let task = self.resume(id)?;
        let pages = task
            .client
            .session_pages(&task.path, &task.id)
            .map_err(reason)?;
        if pages.sequence() != after
            || message == 0
            || pages
                .transcript
                .checkpoint
                .is_none_or(|last| message as usize > last)
        {
            return Ok(ActionResult::Stale);
        }
        task.client
            .undo(&task.path, &task.id, message as usize)
            .map_err(reason)?;
        Ok(done())
    }

    pub(super) fn message(
        &self,
        id: &str,
        input: Submission,
        queued: bool,
    ) -> Result<ActionResult> {
        if input.text.trim().is_empty() || input.text.len() > 128 * 1024 {
            return Err(refused("invalid_goal"));
        }
        let (project, session) = route(id)?;
        let path = self.access.recent_project(project).map_err(reason)?;
        {
            let tasks = self
                .tasks
                .live
                .lock()
                .map_err(|_| refused("session_failed"))?;
            if let Some(live) = tasks.get(id) {
                if live.control.cancelled() {
                    return Ok(ActionResult::Stale);
                }
                if queued {
                    let mut entries = live.client.pending(&path, session).map_err(reason)?;
                    entries.push(input);
                    live.client
                        .replace_pending(&path, session, &entries)
                        .map_err(reason)?;
                } else {
                    live.steer(&path, session, input)?;
                }
                return Ok(done());
            }
        }
        if queued {
            return Ok(ActionResult::Stale);
        }
        let task = self.resume(id)?;
        self.launch(task, input, None)
    }

    pub(super) fn queued(&self, id: &str, send: bool, token: &str) -> Result<ActionResult> {
        let (project, session) = route(id)?;
        let path = self.access.recent_project(project).map_err(reason)?;
        let tasks = self
            .tasks
            .live
            .lock()
            .map_err(|_| refused("session_failed"))?;
        let active = tasks.get(id);
        if active.is_some_and(|live| live.control.cancelled()) {
            return Ok(ActionResult::Stale);
        }
        let resumed = if active.is_none() {
            Some(self.resume(id)?)
        } else {
            None
        };
        let client = active
            .map(|live| &live.client)
            .or_else(|| resumed.as_ref().map(|task| &task.client))
            .ok_or_else(|| refused("session_failed"))?;
        let root = client
            .consent
            .state_root(&path, false)
            .map_err(|_| refused("session_missing"))?;
        let (mut entries, stored) =
            ievolve_store::Store::pending_snapshot(&root, &*client.credentials, session)
                .map_err(|_| refused("queue_unavailable"))?;
        if entries.is_empty() || stored.as_deref() != Some(token) {
            return Ok(ActionResult::Stale);
        }
        let head = entries.remove(0);
        // Keep the controller lease through dispatch and rollback. Consent
        // can change between displaying the queue and sending its head.
        let owner = client.clone();
        client
            .replace_pending(&path, session, &entries)
            .map_err(reason)?;
        if !send {
            return Ok(done());
        }
        let result = if let Some(live) = active {
            live.steer(&path, session, head.clone()).map(|()| done())
        } else {
            drop(tasks);
            self.launch(
                resumed.ok_or_else(|| refused("session_failed"))?,
                head.clone(),
                None,
            )
        };
        if result.is_err() {
            entries.insert(0, head);
            owner
                .replace_pending(&path, session, &entries)
                .map_err(reason)?;
        }
        result
    }
}

fn done() -> ActionResult {
    ActionResult::Done { session: None }
}

impl Live {
    fn steer(&self, path: &Path, id: &str, input: Submission) -> Result<()> {
        self.client
            .record_steering(path, id, &input.text, input.pasted)
            .map_err(reason)?;
        self.control
            .display
            .lock()
            .map_err(|_| refused("session_failed"))?
            .push(input.text.clone());
        self.control.steer(input.text);
        Ok(())
    }
}

struct Conversation {
    client: CloudAccess,
    path: PathBuf,
    id: String,
    route: String,
    scope: Arc<Context>,
}

struct Pasted;

impl crate::User for Pasted {
    fn pasted(&self) -> bool {
        true
    }
    fn answer(
        &self,
        _: &ievolve_core::AgentEvent,
    ) -> std::result::Result<Option<String>, ievolve_core::RunError> {
        Ok(None)
    }
}

impl Conversation {
    fn key(&self) -> String {
        format!("{}{}", self.route, self.id)
    }

    fn journal(&self) -> Result<Session> {
        let root = self
            .client
            .consent
            .state_root(&self.path, false)
            .map_err(|_| refused("session_missing"))?;
        Session::open(&root, &*self.client.credentials, Some(&self.id)).map_err(reason)
    }

    fn save(&self, message: &Submission, first: bool) -> Result<()> {
        let model = self.client.selection.clone().unwrap_or_default();
        if !model.local() && !self.client.check_consent(&self.path) {
            return Err(refused("project_consent_required"));
        }
        let key = self
            .client
            .redaction(&model)
            .get(crate::access::NAME)
            .map_err(|_| refused("credential_unavailable"))?;
        let mut journal = self.journal()?;
        if first {
            journal
                .desktop_scope((*self.scope).clone())
                .map_err(reason)?;
        }
        journal
            .display_input(redact(&message.text, &key))
            .map_err(reason)?;
        Ok(())
    }

    fn failure(&self, error: Refusal) {
        if let Ok(mut journal) = self.journal() {
            let code = redact(&error.code, &"".into());
            let _ = journal.record_event(&ievolve_core::AgentEvent::Notice(format!(
                "Task stopped ({code})"
            )));
        }
    }

    fn run(
        &self,
        mut running: Running,
        mut control: Control,
        mut message: Submission,
        mut plan: bool,
    ) -> Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| refused("runtime_unavailable"))?;
        #[cfg(test)]
        let limits = if running.tasks.recording.is_some() {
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
        let record = running.tasks.recording.clone().flatten();
        #[cfg(not(test))]
        let record: Option<PathBuf> = None;

        loop {
            let task = crate::Action::Run {
                goal: &message.text,
                options: SessionOptions {
                    id: Some(&self.id),
                    limits,
                    record: record.as_deref(),
                    mode: crate::PermissionMode::ReadOnly,
                    writes: crate::Writes::Disabled,
                    checks: vec![],
                    remove_checks: vec![],
                    plan,
                    approve_plan: false,
                    user: message.pasted.then_some(&Pasted as &dyn crate::User),
                },
            };
            let result = runtime.block_on(self.client.act_controlled(
                &self.path,
                task,
                control.clone(),
                |_| Ok(()),
            ));
            // Serialize the idle transition with Enter/Tab. A late Enter is
            // delivered before the FIFO even if the last reply just finished.
            let mut list = running
                .tasks
                .live
                .lock()
                .map_err(|_| refused("session_failed"))?;
            if let Err(error) = result {
                self.failure(error);
                list.remove(&running.id);
                running.finished = true;
                return Ok(());
            }
            let mut entries = self.client.pending(&self.path, &self.id).map_err(reason)?;
            for text in control.take_pending().into_iter().rev() {
                entries.insert(0, Submission { text, pasted: true });
            }
            if control.cancelled() || entries.is_empty() {
                list.remove(&running.id);
                running.finished = true;
                return Ok(());
            }
            message = entries.remove(0);
            self.save(&message, false)?;
            self.client
                .replace_pending(&self.path, &self.id, &entries)
                .map_err(reason)?;
            control = Control::default();
            control.context = Some(self.scope.clone());
            list.get_mut(&running.id)
                .ok_or_else(|| refused("session_failed"))?
                .control = control.clone();
            plan = false;
        }
    }
}
