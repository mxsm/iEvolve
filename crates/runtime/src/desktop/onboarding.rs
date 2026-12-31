//! Changing local execution access requires a separate user review.
use super::{
    Action, ActionResult, Desktop, ExecutorId, GrantMode,
    client::{reason, refused},
};
use crate::Refusal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum StartupMode {
    Initial,
    ReadOnly,
    FileReview,
    Local,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AccessReview {
    pub project: String,
    pub set_default: bool,
    #[serde(default)]
    pub files_only: bool,
}

impl Desktop {
    pub fn choose_project(
        &self,
        pick: impl FnOnce() -> Option<std::path::PathBuf>,
    ) -> Result<ActionResult, Refusal> {
        let path = pick().ok_or_else(|| refused("approval_declined"))?;
        self.access.remember_project(&path).map_err(reason)?;
        Ok(ActionResult::Done { session: None })
    }

    pub(super) fn finish_setup(
        &self,
        revision: &str,
        project: Option<&str>,
        target: StartupMode,
        set_default: bool,
    ) -> Result<ActionResult, Refusal> {
        if target == StartupMode::Initial || (target == StartupMode::ReadOnly && set_default) {
            return Err(refused("invalid_preferences"));
        }
        let current = self.preferences()?.data;
        if current.revision != revision {
            return Ok(ActionResult::Stale);
        }
        if !self.tray()?.data.is_empty() {
            return Err(refused("session_busy"));
        }
        let mut values = current.values;
        let selected = project
            .map(|id| self.access.recent_project(id).map_err(reason))
            .transpose()?;
        let files_only = target == StartupMode::FileReview;
        if target == StartupMode::ReadOnly {
            values.startup = StartupMode::ReadOnly;
            values.executor = ExecutorId::Native;
            values.mode = GrantMode::Read;
        } else {
            let project = project.ok_or_else(|| refused("project_unavailable"))?;
            let path = selected.ok_or_else(|| refused("project_unavailable"))?;
            if files_only && values.startup == StartupMode::Initial {
                return Err(refused("setup_read_only"));
            }
            let _review = self.acquire_review(project)?;
            let default = if set_default {
                "Use Ask for approval by default for new native chats."
            } else {
                "Keep the current default for new chats."
            };
            let scope = AccessReview {
                project: path.display().to_string(),
                set_default,
                files_only,
            };
            let (title, message) = if files_only {
                (
                    "Enable individual file reviews?",
                    format!(
                        "Project {}\nAllow native file reviews across projects. {default} Every text edit needs separate approval. Commands, external workers and verification stay disabled. Chats started or continued in this mode keep this restriction. Project connections stay unchanged.",
                        scope.project
                    ),
                )
            } else {
                (
                    "Enable local commands?",
                    format!(
                        "Project {}\nAllow approval requests for local commands across projects. {default} Approved programs run as you and can access files outside the project and use the network. Review each command and edit. Project connections stay unchanged.",
                        scope.project
                    ),
                )
            };
            if ievolve_store::redact::redact(&message, &self.knowledge_key()?) != message {
                return Err(refused("invalid_preferences"));
            }
            let dialog = self.tasks.prompts.dialog(
                &format!("knowledge-{project}"),
                "Setup",
                crate::Control::default(),
                false,
            );
            if !dialog
                .review_with(
                    title,
                    &message,
                    Some(super::prompts::ReviewScope::Access(scope)),
                )
                .map_err(reason)?
            {
                return Err(refused("approval_declined"));
            }
            if self.access.recent_project(project).map_err(reason)? != path {
                return Ok(ActionResult::Stale);
            }
            values.startup = target;
            if files_only {
                values.executor = ExecutorId::Native;
            }
            if set_default {
                values.mode = GrantMode::Each;
            }
        }
        self.save_preferences(revision, values)
    }

    /// The shell also applies this check to actions with a native window or file picker.
    pub fn guard(&self, action: &Action) -> Result<(), Refusal> {
        if matches!(
            action,
            Action::Interrupt { .. }
                | Action::PauseRun { .. }
                | Action::ResumeRun { .. }
                | Action::Updates { .. }
                | Action::FinishSetup { .. }
                | Action::ReviewFiles { .. }
                | Action::NativeConnection(_)
                | Action::CompleteNativeSetup(_)
                | Action::ChooseProject {}
                | Action::Configure { .. }
                | Action::ManageAccess { .. }
                | Action::ProjectSetting { .. }
                | Action::ForgetProject { .. }
        ) {
            return Ok(());
        }
        let startup = self.access.preferences().map_err(reason)?.startup;
        if matches!(startup, StartupMode::Initial | StartupMode::Local) {
            return Ok(());
        }
        let files_only = startup == StartupMode::FileReview;
        match action {
            Action::Start {
                who: ExecutorId::Native,
                mode: GrantMode::Each,
                ..
            } if files_only => Ok(()),
            Action::Undo { id, .. } | Action::Proceed { id, .. } if files_only => {
                let session = self.session(id)?.data.data;
                if session.who == ExecutorId::Native && matches!(session.mode, GrantMode::Each) {
                    return Ok(());
                }
                Err(refused("setup_read_only"))
            }
            Action::Start {
                who: ExecutorId::Native,
                mode: GrantMode::Read,
                ..
            }
            | Action::OpenPreview {
                source_session: None,
                ..
            } => Ok(()),
            Action::Message { id, .. }
            | Action::RecoverTask {
                id,
                choice: super::TaskRemedy::Retry,
                ..
            }
            | Action::CitePreview { id, .. }
            | Action::Comment { id, .. }
            | Action::Queue { id, .. }
            | Action::Answer { id, .. } => {
                let session = self.session(id)?.data.data;
                if session.who == ExecutorId::Native
                    && (matches!(session.mode, GrantMode::Read)
                        || (files_only && matches!(session.mode, GrantMode::Each)))
                {
                    return Ok(());
                }
                Err(refused("setup_read_only"))
            }
            _ => Err(refused("setup_read_only")),
        }
    }

    pub fn guard_window(&self, action: &Action) -> Result<(), Refusal> {
        if matches!(
            action,
            Action::FinishSetup { .. }
                | Action::ReviewFiles { .. }
                | Action::NativeConnection(_)
                | Action::CompleteNativeSetup(_)
                | Action::ChooseProject {}
                | Action::Configure { .. }
                | Action::ManageAccess { .. }
                | Action::ProjectSetting { .. }
        ) {
            return Ok(());
        }
        if self.access.preferences().map_err(reason)?.startup == StartupMode::Initial {
            return Err(refused("setup_read_only"));
        }
        self.guard(action)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Sequence;
    use super::*;
    type Test = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn only_approval_enables_local_commands() -> Test {
        review_setup(false)
    }

    #[test]
    fn only_a_separate_approval_allows_file_review_without_commands() -> Test {
        review_setup(true)
    }

    fn review_setup(files_only: bool) -> Test {
        use std::time::{Duration, Instant};
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("shop");
        std::fs::create_dir(&path)?;
        let access = super::super::test_client(temp.path());
        let project = access.remember_project(&path)?;
        let desktop = Desktop::new(access.clone()).with_prompts(super::super::Prompts::default());
        desktop.finish_setup(
            &desktop.preferences()?.data.revision,
            None,
            StartupMode::ReadOnly,
            false,
        )?;
        let mut forged = desktop.preferences()?.data;
        forged.values.startup = StartupMode::FileReview;
        assert!(matches!(
            desktop.act(Action::Configure {
                revision: forged.revision,
                values: forged.values
            }),
            ActionResult::Refused { .. }
        ));
        for (allow, set_default) in [(false, false), (true, false), (true, true)] {
            desktop.finish_setup(
                &desktop.preferences()?.data.revision,
                None,
                StartupMode::ReadOnly,
                false,
            )?;
            let client = desktop.clone();
            let revision = desktop.preferences()?.data.revision;
            let pending = if files_only {
                Action::ReviewFiles {
                    revision,
                    project: project.clone(),
                    set_default,
                }
            } else {
                Action::FinishSetup {
                    revision,
                    project: Some(project.clone()),
                    read_only: false,
                    set_default: Some(set_default),
                }
            };
            assert!(desktop.guard_window(&pending).is_ok());
            let task = std::thread::spawn(move || client.act(pending));
            let begin = Instant::now();
            let request = loop {
                if let Some(request) = desktop.knowledge_review(&project)?.data {
                    break request;
                }
                if task.is_finished() || begin.elapsed() > Duration::from_secs(10) {
                    return Err("setup review missing".into());
                }
                std::thread::sleep(Duration::from_millis(15));
            };
            let scope = request.access.as_ref().ok_or("missing access review")?;
            assert_eq!(scope.files_only, files_only);
            assert_eq!(scope.set_default, set_default);
            assert_eq!(
                scope.project,
                access.recent_project(&project)?.display().to_string()
            );
            assert!(request.native.is_none());
            assert_eq!(
                desktop.preferences()?.data.values.startup,
                StartupMode::ReadOnly
            );
            assert!(matches!(
                desktop
                    .tasks
                    .prompts
                    .approve(&request.session, &request.id, "stale", true),
                ActionResult::Stale
            ));
            assert!(matches!(
                desktop.tasks.prompts.approve(
                    &request.session,
                    &request.id,
                    &request.digest,
                    allow
                ),
                ActionResult::Done { .. }
            ));
            let result = task.join().map_err(|_| "setup panicked")?;
            assert!(matches!(
                desktop
                    .tasks
                    .prompts
                    .approve(&request.session, &request.id, &request.digest, true),
                ActionResult::Stale
            ));
            assert_eq!(matches!(result, ActionResult::Done { .. }), allow);
            let saved = Desktop::new(access.clone()).preferences()?.data.values;
            assert_eq!(
                saved.startup,
                match (allow, files_only) {
                    (false, _) => StartupMode::ReadOnly,
                    (true, true) => StartupMode::FileReview,
                    (true, false) => StartupMode::Local,
                }
            );
            assert_eq!(matches!(saved.mode, GrantMode::Each), allow && set_default);
            assert!(!access.check_consent(&path));
            if files_only && allow {
                let action = |who, mode| Action::Start {
                    pasted: None,
                    project: project.clone(),
                    text: "review".into(),
                    model_choice: None,
                    plan: None,
                    who,
                    mode,
                    selection: None,
                };
                assert!(
                    desktop
                        .guard_window(&action(ExecutorId::Native, GrantMode::Each))
                        .is_ok()
                );
                assert!(
                    desktop
                        .guard_window(&action(ExecutorId::Native, GrantMode::Auto))
                        .is_err()
                );
                assert!(
                    desktop
                        .guard_window(&action(ExecutorId::Codex, GrantMode::Each))
                        .is_err()
                );
            }
        }
        Ok(())
    }

    #[test]
    fn preferences_alone_cannot_grant_local_commands() -> Test {
        let temp = tempfile::tempdir()?;
        let project = temp.path().join("project");
        std::fs::create_dir(&project)?;
        let access = super::super::test_client(temp.path());
        let client = Desktop::new(access.clone());
        client.choose_project(|| Some(project.clone()))?;
        let id = client.projects()?.data[0]
            .id
            .clone()
            .ok_or("missing project")?;
        let prefs = client.preferences()?.data;
        let mut forged = prefs.values;
        forged.startup = StartupMode::Local;
        assert!(matches!(
            client.act(Action::Configure {
                revision: prefs.revision.clone(),
                values: forged
            }),
            ActionResult::Refused { .. }
        ));
        assert!(
            client
                .finish_setup(&prefs.revision, Some("missing"), StartupMode::Local, false)
                .is_err()
        );
        assert!(matches!(
            client.finish_setup(&prefs.revision, Some(&id), StartupMode::ReadOnly, false)?,
            ActionResult::Done { .. }
        ));
        let reopened = Desktop::new(access);
        assert_eq!(
            reopened.preferences()?.data.values.startup,
            StartupMode::ReadOnly
        );
        let start = |mode| Action::Start {
            pasted: None,
            model_choice: None,
            plan: None,
            project: id.clone(),
            text: "read".into(),
            mode,
            who: ExecutorId::Native,
            selection: None,
        };
        assert!(reopened.guard(&start(GrantMode::Read)).is_ok());
        for request in [
            start(GrantMode::Each),
            start(GrantMode::Auto),
            Action::OpenPreview {
                project: id.clone(),
                port: 8000,
                source_session: Some("s".into()),
            },
            Action::Undo {
                id: "s".into(),
                message: 1,
                after: Sequence::try_from(0).map_err(refused)?,
            },
        ] {
            assert_eq!(
                reopened.guard(&request).err().ok_or("granted")?.code,
                "setup_read_only"
            );
        }
        assert!(!reopened.access.check_consent(&project));
        assert!(reopened.projects()?.data[0].sessions.is_empty());
        Ok(())
    }
}
