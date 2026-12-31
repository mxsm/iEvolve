//! Local context selection and desktop tasks. The shell supplies a
//! registered project ID and exclusions, never a path, grant or command.
mod external;
#[cfg(test)]
mod stopped;
mod takeover;
pub(super) mod tray;
use super::{
    ActionResult, CarriedItem, CarriedKind, Desktop, ExecutorId, GrantMode, HomeArgs, ModelChoice,
    Preflight, Selection, Sequence, Snapshot,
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
    pub(super) key_generation: Arc<std::sync::atomic::AtomicU64>,
    pub(super) key_writer: Arc<Mutex<()>>,
    pub(super) updates: Arc<Mutex<super::updates::LastCheck>>,
    pub(super) max_micros: Option<u32>,
    notify: Option<Arc<dyn Fn(tray::Notification) + Send + Sync>>,
    comparisons: external::Comparisons,
    pub(super) discoveries: super::equipment::Discoveries,
    pub(super) reviews: Arc<Mutex<std::collections::HashSet<String>>>,
    pub(super) prompts: super::Prompts,
    pub(super) probes: super::programs::Cache,
    #[cfg(test)]
    pub(crate) available: Option<u64>,
    #[cfg(test)]
    pub(crate) missing_local: bool,
    #[cfg(test)]
    pub(crate) short_turn: bool,
    live: Arc<Mutex<HashMap<String, Live>>>,
    #[cfg(test)]
    recording: Option<Option<PathBuf>>,
}

impl Tasks {
    pub(super) fn capped_limits(&self, mut limits: crate::Limits) -> crate::Limits {
        if let Some(cap) = self.max_micros {
            limits.usd_micros = limits.usd_micros.min(cap.into());
        }
        limits
    }

    pub(super) fn running(&self, id: &str) -> bool {
        self.live.lock().is_ok_and(|list| list.contains_key(id))
    }

    pub(super) fn run_control(&self, id: &str) -> Option<super::RunControl> {
        use super::RunControl;
        use crate::PauseState;
        let list = self.live.lock().ok()?;
        let live = list.get(id).filter(|l| !l.exclusive)?;
        Some(match live.control.pause_state() {
            PauseState::Running(token) => RunControl::Running {
                token: token.to_string(),
            },
            PauseState::Paused(token) => RunControl::Paused {
                token: token.to_string(),
            },
            PauseState::Requested => RunControl::Requested,
            PauseState::Inactive => return None,
        })
    }

    pub(super) fn change_pause(&self, id: &str, token: &str, pause: bool) -> ActionResult {
        let Ok(list) = self.live.lock() else {
            return ActionResult::Stale;
        };
        let Some(live) = list.get(id).filter(|l| !l.exclusive) else {
            return ActionResult::Stale;
        };
        let Ok(current) = token.parse::<u64>() else {
            return ActionResult::Stale;
        };
        if token != current.to_string() {
            return ActionResult::Stale;
        }
        let changed = if pause {
            live.control.request_pause(current)
        } else {
            live.control.resume_paused(current)
        };
        if changed { done() } else { ActionResult::Stale }
    }

    pub(super) fn working_in(&self, project: &str) -> bool {
        self.comparisons.contains(project)
            || self
                .reviews
                .lock()
                .map_or(true, |active| active.contains(project))
            || self
                .live
                .lock()
                .is_ok_and(|list| list.keys().any(|key| key.starts_with(project)))
    }
}

struct Live {
    exclusive: bool,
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
    installation: Option<String>,
    view: Preflight,
    context: Context,
    required: Vec<ievolve_core::Check>,
    optional: Vec<ievolve_core::Check>,
}

#[derive(Clone, Copy)]
enum Turn {
    Start { plan: bool },
    Continue,
    Proceed,
}

impl ModelChoice {
    fn resolve(&self) -> Result<crate::Selection> {
        let model = crate::select(&self.model, Some(&self.effort)).map_err(reason)?;
        crate::desktop_profile(&model.model).map_err(reason)?;
        Ok(model)
    }
}

impl Desktop {
    // A draft can override the native model, never the cost cap or permissions.
    // Preview and launch both resolve the choice before reading project context.
    pub(super) fn for_task(&self, who: ExecutorId, choice: Option<ModelChoice>) -> Result<Self> {
        let mut task = self.clone();
        if let Some(choice) = choice {
            if who != ExecutorId::Native {
                return Err(refused("operation_unavailable"));
            }
            task.access = task.access.with_model(choice.resolve()?);
        }
        Ok(task)
    }

    fn preview(
        &self,
        project: &Path,
        id: &str,
        text: &str,
        omit: &[String],
        target: (bool, ExecutorId),
        launching: bool,
    ) -> Result<Preview> {
        let (ask, who) = target;
        if who == ExecutorId::All {
            return Err(refused("operation_unavailable"));
        }
        let programs = self.programs(project, who, launching);
        let model = self.access.selection.clone().unwrap_or_default();
        let local = match who {
            ExecutorId::Dsh | ExecutorId::Pi => true,
            ExecutorId::Native => model.local(),
            _ => false,
        };
        let deepseek = who == ExecutorId::Native && model.deepseek();
        let files_only =
            self.access.preferences().map_err(reason)?.startup == super::StartupMode::FileReview;
        if files_only && launching && who != ExecutorId::Native {
            return Err(refused("setup_read_only"));
        }
        let mut context = Context {
            ask,
            files_only,
            ..Default::default()
        };
        let mut required = Vec::new();
        let mut optional = Vec::new();
        let mut view = Preflight {
            files_only: files_only.then_some(true),
            executors: Some(programs.options),
            sample: String::new(),
            model: Some(match who {
                ExecutorId::Dsh | ExecutorId::Pi => crate::LOCAL_MODEL.into(),
                ExecutorId::Codex => "gpt-5.4-mini".into(),
                _ => model.model.clone(),
            }),
            effort: (who == ExecutorId::Native).then_some(model.effort),
            profiles: None,
            revision: None,
            carried: vec![],
            criteria: vec![],
        };
        if who != ExecutorId::Native && (!ask || programs.selected.is_none()) {
            if launching {
                let code = view
                    .executors
                    .iter()
                    .flatten()
                    .find(|c| c.id == who)
                    .and_then(|c| c.reason.as_deref())
                    .unwrap_or("executor_review");
                return Err(refused(code));
            }
            return Ok(Preview {
                view,
                context,
                required,
                optional,
                installation: None,
            });
        }
        let provider = if deepseek {
            crate::NativeProvider::DeepSeek
        } else {
            crate::NativeProvider::OpenAi
        };
        if local || self.access.permits_provider(project, provider) {
            let store = self.access.project_store(project).map_err(reason)?;
            let key = if local {
                self.access.memory_key(&store).map_err(reason)?
            } else {
                self.knowledge_key()?
            };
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
                    context.hook_checks.push(check.clone());
                    optional.push(check);
                }
            }
            let audience = if local {
                Audience::Local
            } else {
                Audience::Cloud
            };
            let invalid = |e| reason(store_error(e));
            if !deepseek && store.offer_memory_tools(audience).map_err(invalid)? {
                let mut entries = Vec::new();
                if who == ExecutorId::Native {
                    for due in store.due_todos().map_err(invalid)? {
                        entries.extend(store.usable_memory(due.id, audience).map_err(invalid)?);
                    }
                }
                let due = entries.iter().map(|e| e.id).collect::<Vec<_>>();
                entries.extend(
                    store
                        .recall(text, audience, Recall::Start, &due)
                        .map_err(invalid)?,
                );
                for entry in entries
                    .into_iter()
                    .filter(|e| {
                        who == ExecutorId::Native
                            || e.details.kind != Some(ievolve_store::memory::Kind::Todo)
                    })
                    .take(20)
                {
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
            if !deepseek {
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
        }
        let body = serde_json::to_vec(&(
            id,
            text,
            self.tasks.max_micros,
            who,
            &programs.selected,
            ask,
            &required,
            &view,
        ))
        .map_err(|_| refused("invalid_preview"))?;
        view.revision = Some(hex::encode(Sha256::digest(body)));
        Ok(Preview {
            installation: programs.selected,
            view,
            context,
            required,
            optional,
        })
    }

    pub fn home(&self, args: HomeArgs) -> Result<Snapshot<Preflight>> {
        if matches!(args.mode, Some(GrantMode::Auto)) {
            return Err(refused("invalid_mode"));
        }
        let id = args.project.ok_or_else(|| refused("project_missing"))?;
        let path = self.access.recent_project(&id).map_err(reason)?;
        let who = args.who.unwrap_or(ExecutorId::Native);
        let mut preview = self.for_task(who, args.model_choice)?.preview(
            &path,
            &id,
            &args.text.unwrap_or_default(),
            &[],
            (matches!(args.mode, Some(GrantMode::Each)), who),
            false,
        )?;
        // Only the effective model and effort belong in the review revision.
        if who == ExecutorId::Native {
            preview.view.profiles = Some(super::preferences::model_profiles());
        }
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
        message: Submission,
        selection: Selection,
        plan: bool,
        ask: bool,
        who: ExecutorId,
    ) -> Result<ActionResult> {
        let Submission { text, pasted } = message;
        if text.trim().is_empty() || text.len() > 128 * 1024 {
            return Err(refused("invalid_goal"));
        }
        let path = self.access.recent_project(&project).map_err(reason)?;
        let model = self.access.selection.clone().unwrap_or_default();
        if who == ExecutorId::Native {
            self.access.check_native(&path, &model).map_err(reason)?;
        }
        if plan && who != ExecutorId::Native {
            return Err(refused("operation_unavailable"));
        }
        let Preview {
            installation,
            view,
            context,
            required,
            optional,
        } = self.preview(&path, &project, &text, &selection.omit, (ask, who), true)?;
        if view.revision.as_ref() != Some(&selection.revision)
            || !selection.omit.iter().all(|key| {
                view.carried.iter().any(|c| c.choice.as_ref() == Some(key))
                    || view.criteria.iter().any(|c| c.choice.as_ref() == Some(key))
            })
        {
            return Ok(ActionResult::Stale);
        }
        if who != ExecutorId::Native {
            self.tasks.space(&self.access, &path)?;
            return self.external(external::Launch {
                project,
                path,
                goal: text,
                who,
                installation: installation.ok_or_else(|| refused("executor_missing"))?,
                context,
                required,
                optional,
            });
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
        self.launch(task, Submission { text, pasted }, Turn::Start { plan })
    }

    fn resume(&self, key: &str) -> Result<Conversation> {
        self.resume_at(key).map(|(task, _)| task)
    }

    fn resume_at(&self, key: &str) -> Result<(Conversation, Sequence)> {
        let (project, id) = route(key)?;
        let path = self.access.recent_project(project).map_err(reason)?;
        let (client, _) = self.access.claim(&path, Some(id)).map_err(reason)?;
        let pages = client.session_pages(&path, id).map_err(reason)?;
        let sequence = pages.sequence();
        if pages.transcript.agent.is_some() {
            return Err(refused("read_only_session"));
        }
        let scope = pages
            .transcript
            .scope
            .ok_or_else(|| refused("read_only_session"))?;
        let selection = crate::switching::restore(pages.transcript.selection).map_err(reason)?;
        let task = Conversation {
            client: client.with_model(selection),
            path,
            id: id.into(),
            route: format!("{project}-"),
            scope: Arc::new(scope),
        };
        Ok((task, sequence))
    }

    fn launch(
        &self,
        mut task: Conversation,
        message: Submission,
        turn: Turn,
    ) -> Result<ActionResult> {
        // A retry can restore a scope saved before the user disabled commands.
        // Persist the tighter limit before any new input reaches the worker.
        if self.access.preferences().map_err(reason)?.startup == super::StartupMode::FileReview {
            Arc::make_mut(&mut task.scope).files_only = true;
        }
        let key = task.key();
        task.save(&message, matches!(turn, Turn::Start { .. }))?;
        let mut control = Control::default();
        control.context = Some(task.scope.clone());
        let live = Live {
            exclusive: false,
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
        let observer = self.clone();
        std::thread::Builder::new()
            .name("desktop-session".into())
            .spawn(move || {
                // Keep the desktop owner visible through runtime shutdown and
                // failure recording, including errors before the first turn.
                let mut running = running;
                let result = task.run(&mut running, &mut control, message, turn);
                let ok = matches!(result, Ok(true));
                if let Err(error) = result {
                    // Finish an in-flight interrupt or queue write before
                    // opening the journal. Refuse new inputs during shutdown
                    // without blocking other sessions on this one's writer.
                    if let Ok(mut tasks) = running.tasks.live.lock()
                        && let Some(live) = tasks.get_mut(&running.id)
                    {
                        live.exclusive = true;
                    }
                    task.failure(error);
                }
                observer.outcome(&running.id, ok, &control);
            })
            .map_err(|_| refused("runtime_unavailable"))?;
        Ok(ActionResult::Done { session: Some(key) })
    }

    pub(super) fn proceed(&self, id: &str, after: Sequence) -> Result<ActionResult> {
        let (task, sequence) = self.resume_at(id)?;
        if !task.scope.ask || sequence != after || task.journal()?.pending_plan().is_none() {
            return Ok(ActionResult::Stale);
        }
        // The kernel asks the user to approve the exact saved plan before
        // sending this follow-up. A plan grants no tool permissions.
        self.launch(task, "Carry out the approved plan.".into(), Turn::Proceed)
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
        if live.exclusive {
            return Ok(done());
        }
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

    pub(super) fn map_change(
        &self,
        id: &str,
        file: u32,
        token: &str,
        criterion: Option<u32>,
    ) -> Result<ActionResult> {
        let task = self.resume(id)?;
        let pages = task
            .client
            .session_pages(&task.path, &task.id)
            .map_err(reason)?;
        let Some((_, path)) = pages.reviewed(file, token).map_err(reason)? else {
            return Ok(ActionResult::Stale);
        };
        if criterion.is_some_and(|n| n as usize >= pages.transcript.checks.len()) {
            return Ok(ActionResult::Stale);
        }
        task.journal()?
            .map_change(pages.revision(&path).map_err(reason)?, criterion)
            .map_err(reason)?;
        Ok(done())
    }

    pub(super) fn comment(
        &self,
        id: &str,
        file: u32,
        token: &str,
        line: u32,
        text: String,
    ) -> Result<ActionResult> {
        if text.trim().is_empty() || text.len() > 64 * 1024 {
            return Err(refused("comment_required"));
        }
        let (project, session) = route(id)?;
        let path = self.access.recent_project(project).map_err(reason)?;
        let tasks = self
            .tasks
            .live
            .lock()
            .map_err(|_| refused("session_failed"))?;
        let active = tasks.get(id);
        if active.is_some_and(|live| {
            live.exclusive || live.control.cancelled() || self.tasks.prompts.waiting(id)
        }) {
            return Ok(ActionResult::Stale);
        }
        // Pin the same controller from validation through dispatch. Resolve
        // both the path and source line from Rust's unfiltered patch index.
        let task = if active.is_none() {
            Some(self.resume(id)?)
        } else {
            None
        };
        let pages = self.access.session_pages(&path, session).map_err(reason)?;
        let Some((index, name)) = pages.reviewed(file, token).map_err(reason)? else {
            return Ok(ActionResult::Stale);
        };
        let rows = pages.diff(index, line, 1).map_err(reason)?.rows;
        let Some(super::DiffLine {
            n: Some(number),
            sign,
            ..
        }) = rows.first()
        else {
            return Ok(ActionResult::Stale);
        };
        let side = match sign {
            super::DiffSign::Added => "added",
            super::DiffSign::Removed => "removed",
            super::DiffSign::Context => return Ok(ActionResult::Stale),
        };
        let input = Submission {
            text: format!(
                "Review comment on {name:?}, {side} line {number}:\n{}",
                text.trim()
            ),
            pasted: true,
        };
        if let Some(live) = active {
            live.steer(&path, session, input)?;
            Ok(done())
        } else {
            drop(tasks);
            self.launch(
                task.ok_or_else(|| refused("session_failed"))?,
                input,
                Turn::Continue,
            )
        }
    }

    pub(super) fn message(
        &self,
        id: &str,
        input: Submission,
        queued: bool,
        model_choice: Option<ModelChoice>,
        after: Option<Sequence>,
    ) -> Result<ActionResult> {
        if input.text.trim().is_empty() || input.text.len() > 128 * 1024 {
            return Err(refused("invalid_goal"));
        }
        if model_choice.is_some() != after.is_some() {
            return Ok(ActionResult::Stale);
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
                if model_choice.is_some()
                    || live.exclusive
                    || live.control.cancelled()
                    || self.tasks.prompts.waiting(id)
                {
                    return Ok(ActionResult::Stale);
                }
                live.verify(&path)?;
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
        let (mut task, sequence) = self.resume_at(id)?;
        if let Some(choice) = model_choice {
            // Check the displayed turn and the FIFO while holding the controller lease.
            // Queued inputs were prepared for the previous model.
            if after != Some(sequence)
                || !task
                    .client
                    .pending(&path, session)
                    .map_err(reason)?
                    .is_empty()
            {
                return Ok(ActionResult::Stale);
            }
            let next = choice.resolve()?;
            let saved = task
                .client
                .selection
                .as_ref()
                .ok_or_else(|| refused("original_model_unknown"))?;
            if saved.provider().map_err(reason)? != next.provider().map_err(reason)? {
                return Err(refused("new_session_required"));
            }
            // Reject an incompatible switch before recording either the input or
            // the new selection. A text-only profile rejects image references
            // without opening files, and pasted text never attaches images.
            if !crate::profile(&next.model).map_err(reason)?.images {
                if !input.pasted {
                    crate::pictures::attachments(&task.path, &input.text, None, &next)
                        .map_err(reason)?;
                }
                if task
                    .journal()?
                    .history()
                    .map_err(reason)?
                    .is_some_and(|request| request.items.iter().any(crate::pictures::has_image))
                {
                    return Err(reason(crate::pictures::unsupported()));
                }
            }
            // launch rechecks the project grant and credential before saving the
            // input. The normal turn transition carries the history and scope.
            task.client = task.client.with_model(next);
        }
        self.launch(task, input, Turn::Continue)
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
        if active.is_some_and(|live| live.exclusive || live.control.cancelled())
            || (send && self.tasks.prompts.waiting(id))
        {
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
        if send && let Some(live) = active {
            live.verify(&path)?;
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
                Turn::Continue,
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
    fn verify(&self, path: &Path) -> Result<()> {
        let model = self
            .client
            .selection
            .as_ref()
            .ok_or_else(|| refused("original_model_unknown"))?;
        self.client.check_native(path, model).map_err(reason)
    }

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
        self.client
            .check_native(&self.path, &model)
            .map_err(reason)?;
        let key = self
            .client
            .redaction(&model)
            .redaction_key()
            .map_err(|_| refused("credential_unavailable"))?;
        let mut journal = self.journal()?;
        if first || (self.scope.files_only && !journal.files_only()) {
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
        // A retiring turn or a short catalog reader can still hold the lock.
        // Retry only acquisition. Never replay the turn or repeat an append.
        let start = std::time::Instant::now();
        loop {
            match self.journal() {
                Ok(mut journal) => {
                    let _ = journal.desktop_failure(super::problems::public_code(&error.code));
                    break;
                }
                Err(e)
                    if e.code == "session_busy"
                        && start.elapsed() < std::time::Duration::from_secs(1) =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    }

    fn run(
        &self,
        running: &mut Running,
        control: &mut Control,
        mut message: Submission,
        mut turn: Turn,
    ) -> Result<bool> {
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
        let limits = running.tasks.capped_limits(limits);
        #[cfg(test)]
        let limits = if running.tasks.short_turn {
            crate::Limits {
                seconds: 1,
                ..limits
            }
        } else {
            limits
        };
        #[cfg(test)]
        let record = running.tasks.recording.clone().flatten();
        #[cfg(not(test))]
        let record: Option<PathBuf> = None;

        let project = self
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let task_name = format!("{} · {}", redact(project, &"".into()), self.id);
        loop {
            let model = self
                .client
                .selection
                .as_ref()
                .ok_or_else(|| refused("original_model_unknown"))?;
            self.client
                .check_native(&self.path, model)
                .map_err(reason)?;
            running.tasks.space(&self.client, &self.path)?;
            running.tasks.prerequisites(
                &self.client,
                &self.path,
                self.scope.ask && !self.scope.files_only,
            )?;
            let dialog = running
                .tasks
                .prompts
                .dialog(&running.id, &task_name, control.clone(), message.pasted)
                .for_turn(&self.client, &self.path)
                .map_err(reason)?;
            let task = crate::Action::Run {
                goal: &message.text,
                options: SessionOptions {
                    id: Some(&self.id),
                    limits,
                    record: record.as_deref(),
                    mode: if self.scope.ask {
                        crate::PermissionMode::Ask
                    } else {
                        crate::PermissionMode::ReadOnly
                    },
                    writes: if self.scope.ask {
                        crate::Writes::Project { denied: vec![] }
                    } else {
                        crate::Writes::Disabled
                    },
                    checks: vec![],
                    remove_checks: vec![],
                    plan: matches!(turn, Turn::Start { plan: true }),
                    approve_plan: matches!(turn, Turn::Proceed),
                    user: Some(&dialog),
                },
            };
            let mut failed = false;
            runtime.block_on(self.client.act_controlled(
                &self.path,
                task,
                control.clone(),
                |update| {
                    if let ievolve_core::AgentEvent::Summary { verdict, .. } = update.event {
                        failed = verdict == ievolve_core::Verdict::Failed;
                    }
                    Ok(())
                },
            ))?;
            // Serialize the idle transition with Enter/Tab. A late Enter is
            // delivered before the FIFO even if the last reply just finished.
            let mut list = running
                .tasks
                .live
                .lock()
                .map_err(|_| refused("session_failed"))?;
            let mut entries = self.client.pending(&self.path, &self.id).map_err(reason)?;
            for text in control.take_pending().into_iter().rev() {
                entries.insert(0, Submission { text, pasted: true });
            }
            if control.cancelled() || entries.is_empty() {
                list.remove(&running.id);
                running.finished = true;
                return Ok(!failed);
            }
            message = entries.remove(0);
            self.save(&message, false)?;
            self.client
                .replace_pending(&self.path, &self.id, &entries)
                .map_err(reason)?;
            *control = Control::default();
            control.context = Some(self.scope.clone());
            list.get_mut(&running.id)
                .ok_or_else(|| refused("session_failed"))?
                .control = control.clone();
            turn = Turn::Continue;
        }
    }
}

impl Desktop {
    pub(super) fn recover_task(
        &self,
        id: &str,
        after: Sequence,
        choice: super::TaskRemedy,
    ) -> Result<ActionResult> {
        use super::TaskRemedy;
        let (project, session) = route(id)?;
        let path = self.access.recent_project(project).map_err(reason)?;
        // Claim before inspecting the cursor so two windows cannot spend the same decision.
        let (client, _) = self.access.claim(&path, Some(session)).map_err(reason)?;
        let pages = client.session_pages(&path, session).map_err(reason)?;
        if pages.sequence() != after
            || !self
                .problem(&path, &pages, super::Status::Idle)
                .is_some_and(|p| p.choices.contains(&choice))
        {
            return Ok(ActionResult::Stale);
        }
        if choice != TaskRemedy::Retry {
            if choice != TaskRemedy::Discard {
                self.tasks.space(&client, &path)?;
            }
            return self.recover_worker(client, path, id, &pages.transcript, choice);
        }
        let selection = crate::switching::restore(pages.transcript.selection).map_err(reason)?;
        client.check_native(&path, &selection).map_err(reason)?;
        let Some(scope) = pages.transcript.scope else {
            return Ok(ActionResult::Stale);
        };
        let Some((_, input)) = pages.transcript.inputs.last() else {
            return Ok(ActionResult::Stale);
        };
        let task = Conversation {
            client: client.with_model(selection),
            path,
            id: session.into(),
            route: format!("{project}-"),
            scope: Arc::new(scope),
        };
        // A retry is an explicit new turn. Do not execute the prompt as a local shortcut.
        self.launch(
            task,
            Submission {
                text: input.text.clone(),
                pasted: true,
            },
            Turn::Continue,
        )
    }
}
