//! Trusted operations used by the desktop shell.
use super::{
    Action, ActionResult, Activity, DiffArgs, DiffLine, ExecutorId, GrantMode, LogLine, Page,
    PageArgs, PanelTab, Project, Sequence, SessionData, SessionEvent, SessionPages, SessionSummary,
    SessionView, Snapshot, Status,
};
use crate::{CloudAccess, Refusal};
use ievolve_core::RunError;
use ievolve_store::redact::redact;
use std::sync::{Arc, Mutex};

struct OpenView {
    id: String,
    pages: SessionPages,
    indices: Vec<(u32, String)>,
}

#[derive(Clone)]
pub struct Desktop {
    pub(super) access: CloudAccess,
    pub(super) tasks: super::conversation::Tasks,
    view: Arc<Mutex<Option<Arc<OpenView>>>>,
}

pub(super) fn refused(code: &str) -> Refusal {
    Refusal {
        code: code.into(),
        details: Default::default(),
    }
}

pub(super) fn reason(error: RunError) -> Refusal {
    refused(&error.code)
}

fn public_binding_error(code: &str) -> super::SessionProblem {
    super::SessionProblem {
        code: super::problems::public_code(code).into(),
        choices: Vec::new(),
        remaining: None,
    }
}

fn valid(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn route(id: &str) -> Result<(&str, &str), Refusal> {
    id.split_once('-')
        .filter(|(project, session)| valid(project, 64) && valid(session, 32))
        .ok_or_else(|| refused("session_missing"))
}

impl Desktop {
    pub fn session(&self, id: &str) -> Result<Snapshot<SessionView>, Refusal> {
        // A new writer can create or checkpoint the WAL between the two
        // visibility checks. Read a fresh prefix only for that transient case.
        for delay in [5, 15, 30] {
            match self.session_view(id) {
                Err(error) if error.code == "session_busy" => {
                    std::thread::sleep(std::time::Duration::from_millis(delay))
                }
                result => return result,
            }
        }
        self.session_view(id)
    }

    fn session_view(&self, id: &str) -> Result<Snapshot<SessionView>, Refusal> {
        let (project, session) = route(id)?;
        let path = self.access.recent_project(project).map_err(reason)?;
        // Sample ownership first. An idle status must not be paired with a
        // transcript from before the previous controller released its lease.
        let projects = self.projects()?;
        let row = projects
            .data
            .iter()
            .find(|p| p.id.as_deref() == Some(project))
            .ok_or_else(|| refused("project_missing"))?;
        if row.available == Some(false) {
            return Err(refused("session_busy"));
        }
        let summary = row
            .sessions
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| refused("session_missing"))?;
        let pages = self.access.session_pages(&path, session).map_err(reason)?;
        let seq = pages.sequence();
        let mut indices = Vec::new();
        let mut files = Vec::new();
        for (index, file) in pages.files().map_err(reason)?.into_iter().enumerate() {
            if let Some(file) = file {
                indices.push((
                    u32::try_from(index).map_err(|_| refused("invalid_page"))?,
                    file.token.clone().ok_or_else(|| refused("invalid_page"))?,
                ));
                files.push(file);
            }
        }
        let mut items = pages.conversation().map_err(reason)?;
        if let Some(prompt) = self.tasks.prompts.current(id) {
            if let super::SessionItem::Question { question, .. } = &prompt
                && matches!(items.last(),Some(super::SessionItem::Text{text}) if text==question)
            {
                items.pop();
            }
            items.push(prompt);
        }
        let (pending, token) = pages.pending().map_err(reason)?;
        let running = matches!(summary.status, Status::Now | Status::Term | Status::Ask);
        let panel = pages.panel(running).map_err(reason)?;
        let binding = crate::switching::restore(pages.transcript.selection.clone());
        let unavailable = if pages.transcript.agent.is_none() && !running {
            binding
                .as_ref()
                .map_err(|e| public_binding_error(&e.code))
                .and_then(|model| {
                    self.access
                        .check_native(&path, model)
                        .map_err(|e| public_binding_error(&e.code))
                })
                .err()
        } else {
            None
        };
        let available = unavailable.is_none();
        let files_only = pages
            .transcript
            .scope
            .as_ref()
            .is_some_and(|s| s.files_only)
            || self.access.preferences().map_err(reason)?.startup == super::StartupMode::FileReview;
        let data = SessionData {
            files_only: files_only.then_some(true),
            preview_project: Some(project.into()),
            can_take_over: Some(
                available
                    && !files_only
                    && matches!(summary.status, Status::Idle)
                    && pages.transcript.scope.is_none()
                    && pages.transcript.agent.is_none(),
            ),
            problem: unavailable.or_else(|| self.problem(&path, &pages, summary.status.clone())),
            id: id.into(),
            name: summary.name.clone(),
            project: row.name.clone(),
            items,
            running,
            who: ExecutorId::saved(pages.transcript.agent.as_deref()),
            model_choice: binding
                .as_ref()
                .ok()
                .filter(|_| pages.transcript.agent.is_none())
                .map(|s| super::ModelChoice {
                    model: s.model.clone(),
                    effort: s.effort.clone(),
                }),
            mode: if pages.transcript.agent.is_some()
                || pages.transcript.scope.as_ref().is_some_and(|s| s.ask)
            {
                GrantMode::Each
            } else {
                GrantMode::Read
            },
            usage: String::new(),
            hint: binding
                .ok()
                .map(|s| format!("{} · {}", s.model, s.effort))
                .unwrap_or_default(),
            checks: panel.checks,
            panel_open: false,
            tabs: vec![
                PanelTab::Diff,
                PanelTab::Term,
                PanelTab::Check,
                PanelTab::Plan,
                PanelTab::Preview,
            ],
            note: None,
            queued: pending.first().map(|s| s.text.clone()),
            queue_count: u32::try_from(pending.len()).ok(),
            queue_token: token,
            planning: Some(pages.transcript.planning),
            plan: Some(panel.plan),
            verdict: panel.verdict,
            publication: panel.publication,
            can_proceed: Some(
                available
                    && pages.transcript.proposed
                    && pages.transcript.scope.as_ref().is_some_and(|s| s.ask),
            ),
            checkpoint: pages
                .transcript
                .checkpoint
                .and_then(|n| u32::try_from(n).ok()),
            can_control: Some(
                available
                    && pages.transcript.scope.is_some()
                    && !matches!(summary.status, Status::Term),
            ),
            can_interrupt: Some(self.tasks.running(id)),
            run_control: self.tasks.run_control(id),
            diff_note: None,
            preview: None,
            commands: panel.commands,
            criteria: panel.criteria,
            carried: vec![],
            scope: vec![],
        };
        *self.view.lock().map_err(|_| refused("session_failed"))? = Some(Arc::new(OpenView {
            id: id.into(),
            pages,
            indices,
        }));
        Ok(Snapshot {
            seq,
            data: SessionView { data, files },
        })
    }

    fn page<T>(
        &self,
        args: PageArgs,
        read: impl FnOnce(&OpenView, u32, u32) -> Result<Page<T>, RunError>,
    ) -> Result<Snapshot<Page<T>>, Refusal> {
        if !(1..=500).contains(&args.limit) {
            return Err(refused("invalid_page"));
        }
        let (project, _) = route(&args.id)?;
        self.access.recent_project(project).map_err(reason)?;
        let view = self
            .view
            .lock()
            .map_err(|_| refused("session_failed"))?
            .clone()
            .filter(|v| v.id == args.id)
            .ok_or_else(|| refused("session_missing"))?;
        let data = read(&view, args.offset, args.limit).map_err(reason)?;
        self.access.recent_project(project).map_err(reason)?;
        Ok(Snapshot {
            seq: view.pages.sequence(),
            data,
        })
    }

    pub fn log(&self, args: PageArgs) -> Result<Snapshot<Page<LogLine>>, Refusal> {
        self.page(args, |view, start, size| view.pages.log(start, size))
    }

    pub fn output(&self, args: PageArgs) -> Result<Snapshot<Page<String>>, Refusal> {
        self.page(args, |view, start, size| view.pages.output(start, size))
    }

    pub fn diff(&self, args: DiffArgs) -> Result<Snapshot<Page<DiffLine>>, Refusal> {
        self.page(args.page, |view, start, size| {
            let (file, _) = view
                .indices
                .get(args.file as usize)
                .filter(|(_, token)| args.token.as_ref() == Some(token))
                .ok_or_else(|| RunError {
                    code: "invalid_page".into(),
                })?;
            view.pages.file_page(*file, start, size, args.source)
        })
    }

    pub fn new(access: CloudAccess) -> Self {
        Self {
            access,
            tasks: Default::default(),
            view: Default::default(),
        }
    }

    pub fn with_prompts(mut self, prompts: super::Prompts) -> Self {
        self.tasks.prompts = prompts;
        self
    }

    pub fn projects(&self) -> Result<Snapshot<Vec<Project>>, Refusal> {
        let catalog = self.access.project_catalog().map_err(reason)?;
        let data = catalog
            .projects()
            .iter()
            .map(|project| Project {
                id: Some(project.id.clone()),
                available: Some(project.available),
                name: redact(&project.name, &"".into()),
                sessions: project
                    .sessions
                    .iter()
                    .map(|session| SessionSummary {
                        revision: Some(session.revision()),
                        id: format!("{}-{}", project.id, session.id),
                        name: session.id.clone(),
                        status: match session.activity {
                            _ if self
                                .tasks
                                .prompts
                                .waiting(&format!("{}-{}", project.id, session.id)) =>
                            {
                                Status::Ask
                            }
                            _ if self
                                .tasks
                                .running(&format!("{}-{}", project.id, session.id)) =>
                            {
                                Status::Now
                            }
                            Activity::Terminal => Status::Term,
                            Activity::Running => Status::Now,
                            Activity::Waiting => Status::Ask,
                            Activity::Stopped => Status::Idle,
                        },
                        when: session.last_activity(),
                        route: None,
                    })
                    .collect(),
            })
            .collect();
        Ok(Snapshot {
            seq: Sequence::try_from(0).map_err(refused)?,
            data,
        })
    }

    /// One bounded poll. Only a cursor crosses IPC, including after a gap.
    pub fn follow(&self, id: &str, after: Sequence) -> Result<Option<SessionEvent>, Refusal> {
        let (project, session) = route(id)?;
        let path = self.access.recent_project(project).map_err(reason)?;
        let seq = self
            .access
            .session_pages(&path, session)
            .map_err(reason)?
            .sequence();
        match u64::from(seq).cmp(&after.into()) {
            std::cmp::Ordering::Less => Err(refused("invalid_cursor")),
            std::cmp::Ordering::Equal => Ok(None),
            std::cmp::Ordering::Greater => Ok(Some(SessionEvent::Changed { seq, id: id.into() })),
        }
    }

    pub fn act(&self, action: Action) -> ActionResult {
        if let Err(reason) = self.guard(&action) {
            return ActionResult::Refused { reason };
        }
        match action {
            Action::NativeConnection(change) => self
                .change_connection(change, || None)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::CompleteNativeSetup(request) => self
                .complete_native_setup(request)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::ReviewFiles {
                revision,
                project,
                set_default,
            } => self
                .finish_setup(
                    &revision,
                    Some(&project),
                    super::StartupMode::FileReview,
                    set_default,
                )
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::FinishSetup {
                revision,
                project,
                read_only,
                set_default,
            } => self
                .finish_setup(
                    &revision,
                    project.as_deref(),
                    if read_only {
                        super::StartupMode::ReadOnly
                    } else {
                        super::StartupMode::Local
                    },
                    set_default == Some(true),
                )
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::Configure { revision, values } => self
                .configure(&revision, values)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::ProjectSetting {
                project,
                revision,
                change,
            } => self
                .change_setting(&project, &revision, change, || None)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::ManageAccess {
                project,
                revision,
                change,
            } => self
                .manage_access(&project, &revision, change)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::ManageTools {
                project,
                revision,
                change,
            } => self
                .manage_tools(&project, &revision, change)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::ManageKnowledge {
                project,
                revision,
                change,
            } => self
                .manage_knowledge(&project, &revision, change)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::Compare {
                project,
                text,
                executors,
                selection,
            } => self
                .compare(project, text, executors, selection)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::SelectResult { project, run, who } => self
                .select_result(&project, &run, who)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::EndComparison { project, run } => self
                .end_comparison(&project, &run)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::TakeOver { id, after, mode } => self
                .take_over(&id, after, mode)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::RecoverTask { id, after, choice } => self
                .recover_task(&id, after, choice)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::Start {
                text,
                pasted,
                plan,
                model_choice,
                project,
                who,
                mode: mode @ (GrantMode::Read | GrantMode::Each),
                selection: Some(selection),
            } => self
                .for_task(who, model_choice)
                .and_then(|task| {
                    task.start(
                        project,
                        crate::Submission {
                            text,
                            pasted: pasted.unwrap_or(false),
                        },
                        selection,
                        plan.unwrap_or(false),
                        matches!(mode, GrantMode::Each),
                        who,
                    )
                })
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::Answer {
                id,
                request,
                digest,
                text,
            } => self.tasks.prompts.answer(&id, &request, &digest, text),
            Action::Proceed { id, after } => self
                .proceed(&id, after)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::Message {
                id,
                text,
                queue,
                pasted,
                model_choice,
                after,
            } => self
                .message(
                    &id,
                    crate::Submission {
                        text,
                        pasted: pasted.unwrap_or(false),
                    },
                    queue,
                    model_choice,
                    after,
                )
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::Comment {
                id,
                file,
                line,
                token: Some(token),
                text,
                ..
            } => self
                .comment(&id, file, &token, line, text)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::MapChange {
                id,
                file,
                token,
                criterion,
            } => self
                .map_change(&id, file, &token, criterion)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::PauseRun { id, token } => self.tasks.change_pause(&id, &token, true),
            Action::ResumeRun { id, token } => self.tasks.change_pause(&id, &token, false),
            Action::Interrupt { id } => self
                .interrupt(&id)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::Queue {
                id,
                send,
                token: Some(token),
            } => self
                .queued(&id, send, &token)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::Undo { id, message, after } => self
                .undo(&id, message, after)
                .unwrap_or_else(|reason| ActionResult::Refused { reason }),
            Action::ForgetProject { id } if self.tasks.working_in(&id) => ActionResult::Refused {
                reason: refused("session_busy"),
            },
            Action::ForgetProject { id } if valid(&id, 64) => match self.access.forget_project(&id)
            {
                Ok(true) => {
                    if let Ok(mut current) = self.view.lock()
                        && current.as_ref().is_some_and(|v| v.id.starts_with(&id))
                    {
                        *current = None;
                    }
                    ActionResult::Done { session: None }
                }
                Ok(false) => ActionResult::Stale,
                Err(error) => ActionResult::Refused {
                    reason: reason(error),
                },
            },
            _ => ActionResult::Refused {
                reason: refused("operation_unavailable"),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{Status, test_client};
    use ievolve_core::AgentEvent;
    use ievolve_supervisor::Session;
    use std::fs;

    type Test = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn an_open_view_has_immutable_pages_and_cannot_survive_project_removal() -> Test {
        use crate::desktop::{PageArgs, SessionItem};
        let temp = tempfile::tempdir()?;
        let access = test_client(temp.path());
        let project = temp.path().join("shop");
        fs::create_dir(&project)?;
        let key = access.remember_project(&project)?;
        let root = access.consent.state_root(&project, true)?;
        let mut writer = Session::open(&root, &*access.credentials, None)?;
        let id = format!("{key}-{}", writer.id());
        let desktop = Desktop::new(access.clone());
        writer.record_event(&AgentEvent::Text("discard me".into()))?;
        writer.record_event(&AgentEvent::Discarded)?;
        writer.record_event(&AgentEvent::Text("<script>".into()))?;
        writer.record_event(&AgentEvent::Text("alert(1)</script>".into()))?;
        let before = desktop.session(&id)?;
        assert_eq!(u64::from(before.seq), 4);
        assert!(
            matches!(before.data.data.items.as_slice(), [SessionItem::Text {text}] if text == "<script>alert(1)</script>")
        );
        assert!(
            !serde_json::to_value(&before.data)?
                .as_object()
                .ok_or("not an object")?
                .contains_key("log")
        );
        writer.record_event(&AgentEvent::Text("next".into()))?;
        let page = |limit| {
            desktop.log(PageArgs {
                id: id.clone(),
                offset: 0,
                limit,
            })
        };
        assert_eq!(page(1)?.data.total, 4);
        assert!(page(501).is_err());
        assert_eq!(u64::from(desktop.session(&id)?.seq), 5);
        assert_eq!(page(1)?.data.total, 5);
        access.forget_project(&key)?;
        assert!(page(1).is_err());
        assert!(desktop.session(&id).is_err());
        Ok(())
    }

    #[test]
    fn shell_routes_are_project_scoped_and_invalidation_never_contains_event_data() -> Test {
        let temp = tempfile::tempdir()?;
        let access = test_client(temp.path());
        let project = temp.path().join("shop");
        fs::create_dir(&project)?;
        let key = access.remember_project(&project)?;
        let root = access.consent.state_root(&project, true)?;
        let mut writer = Session::open(&root, &*access.credentials, None)?;
        let desktop = Desktop::new(access.clone());
        let snapshot = desktop.projects()?;
        let row = &snapshot.data[0];
        assert_eq!(row.name, "shop");
        assert_eq!(row.id.as_ref(), Some(&key));
        assert!(!serde_json::to_string(&snapshot)?.contains("projects/"));
        let session = &row.sessions[0];
        assert!(matches!(session.status, Status::Term));
        let zero = Sequence::try_from(0)?;
        assert!(desktop.follow(&session.id, zero)?.is_none());
        writer.record_event(&AgentEvent::Text("private payload".into()))?;
        let event = desktop.follow(&session.id, zero)?.ok_or("missed change")?;
        assert_eq!(
            serde_json::to_value(event)?,
            serde_json::json!({"seq":1,"id":session.id,"kind":"changed"})
        );
        assert!(desktop.follow(&session.id, Sequence::try_from(2)?).is_err());
        assert!(desktop.follow(writer.id(), zero).is_err());
        assert!(desktop.follow("../project/other", zero).is_err());
        drop(writer);
        assert!(matches!(
            desktop.projects()?.data[0].sessions[0].status,
            Status::Idle
        ));
        assert!(matches!(
            desktop.act(Action::ForgetProject { id: key.clone() }),
            ActionResult::Done { .. }
        ));
        assert!(desktop.follow(&session.id, zero).is_err());
        assert!(matches!(
            desktop.act(Action::ForgetProject { id: key }),
            ActionResult::Stale
        ));
        assert!(root.join("state.db").exists());
        Ok(())
    }
}
