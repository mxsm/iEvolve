//! Only a real host probe can unlock the interactive sandbox setup.
use super::{
    Action, ActionResult, Desktop, ExecutorId, GrantMode, Sequence, Snapshot,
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
    Checked,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum Missing {
    Windows,
    Unsupported,
    Python,
    Bubblewrap,
    Inconclusive,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Onboarding {
    pub backend: Option<crate::SandboxBackend>,
    pub project: Option<String>,
    pub tools: Option<crate::ToolReadiness>,
    pub missing: Option<Missing>,
    pub checks: Option<[bool; 4]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SandboxReview {
    pub project: String,
    pub set_default: bool,
    #[serde(default)]
    pub files_only: bool,
}

impl Onboarding {
    fn passed(&self) -> bool {
        self.missing.is_none() && self.checks == Some([true; 4])
    }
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

    pub fn onboarding(&self) -> Result<Snapshot<Onboarding>, Refusal> {
        let state = self
            .tasks
            .readiness
            .lock()
            .map_err(|_| refused("session_busy"))?;
        Ok(Snapshot {
            seq: Sequence::try_from(0).map_err(refused)?,
            data: state.clone(),
        })
    }

    fn can_enable_commands(&self, project: &str, path: &std::path::Path) -> Result<bool, Refusal> {
        let report = self.onboarding()?.data;
        Ok(report.passed()
            && report.project.as_deref() == Some(project)
            && matches!(report.tools, Some(crate::ToolReadiness::Checked { .. }))
            && report.tools == Some(crate::SandboxStatus::check_tools(&self.access, path)))
    }

    pub(super) fn inspect_sandbox(&self, project: Option<&str>) -> Result<ActionResult, Refusal> {
        use ievolve_sandbox::Fault;
        let mut state = self
            .tasks
            .readiness
            .try_lock()
            .map_err(|_| refused("session_busy"))?;
        *state = Onboarding {
            backend: Some(crate::SandboxBackend::current()),
            missing: Some(Missing::Inconclusive),
            ..Default::default()
        };
        let assessment = if let Some(id) = project {
            let path = self.access.recent_project(id).map_err(reason)?;
            let status = crate::SandboxStatus::inspect(Some(&self.access), &path);
            state.project = Some(id.to_owned());
            state.tools = Some(status.tools);
            status.assessment
        } else {
            ievolve_sandbox::assess()
        };
        match assessment {
            Ok(result) => {
                state.missing = None;
                state.checks = Some([
                    result.desktop_blocked,
                    result.ssh_blocked,
                    result.network_blocked,
                    result.edit_allowed,
                ])
            }
            Err(fault) => {
                state.missing = Some(match fault {
                    Fault::Windows => Missing::Windows,
                    Fault::Unsupported => Missing::Unsupported,
                    Fault::Python => Missing::Python,
                    Fault::Bubblewrap => Missing::Bubblewrap,
                    Fault::Inconclusive => Missing::Inconclusive,
                })
            }
        }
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
            if !files_only && !self.can_enable_commands(project, &path)? {
                return Err(refused("sandbox_unavailable"));
            }
            let _review = self.acquire_review(project)?;
            let default = if set_default {
                "Use Ask for approval by default for new native chats."
            } else {
                "Keep the current default for new chats."
            };
            let scope = SandboxReview {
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
                    "Enable sandbox access?",
                    format!(
                        "Project {}\nAll four temporary sandbox checks passed. Enable Ask for approval for all projects. {default} Each edit or sandbox command still requires approval. Project connections stay unchanged.",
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
                    Some(super::prompts::ReviewScope::Sandbox(scope)),
                )
                .map_err(reason)?
            {
                return Err(refused("approval_declined"));
            }
            if (!files_only && !self.can_enable_commands(project, &path)?)
                || self.access.recent_project(project).map_err(reason)? != path
            {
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
                | Action::InspectSandbox { .. }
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
        // A failed or running recheck suspends new writable actions even for an
        // already enrolled desktop. Inspecting never changes saved defaults.
        if startup == StartupMode::Initial
            || (startup == StartupMode::Checked
                && self.tasks.readiness.try_lock().is_ok_and(|report| {
                    report.passed() || (report.missing.is_none() && report.checks.is_none())
                }))
        {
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
            | Action::OpenPreview { sandbox: None, .. } => Ok(()),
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
            Action::InspectSandbox { .. }
                | Action::FinishSetup { .. }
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
    use super::*;
    type Test = Result<(), Box<dyn std::error::Error>>;

    #[test]
    #[ignore = "starts the real sandbox and reviews the actual result"]
    fn checking_is_not_approval_and_declining_keeps_the_desktop_locked() -> Test {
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
        if !files_only {
            desktop.inspect_sandbox(Some(&project))?;
            let result = desktop.onboarding()?.data;
            assert_eq!(result.backend, Some(crate::SandboxBackend::current()));
            assert_eq!(result.checks, Some([true; 4]));
            assert!(matches!(
                result.tools,
                Some(crate::ToolReadiness::Checked {
                    active: 0,
                    omitted: 0
                })
            ));
            let another = temp.path().join("other");
            std::fs::create_dir(&another)?;
            let other = access.remember_project(&another)?;
            assert!(!desktop.can_enable_commands(&other, &another)?);
        }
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
            let scope = request.sandbox.as_ref().ok_or("missing sandbox review")?;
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
                    (true, false) => StartupMode::Checked,
                }
            );
            assert_eq!(matches!(saved.mode, GrantMode::Each), allow && set_default);
            assert!(!access.check_consent(&path));
            if files_only && allow {
                let action = |who, mode| Action::Start {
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
                assert!(!desktop.onboarding()?.data.passed());
                assert!(
                    desktop
                        .finish_setup(
                            &desktop.preferences()?.data.revision,
                            Some(&project),
                            StartupMode::Checked,
                            false
                        )
                        .is_err()
                );
            }
        }
        Ok(())
    }

    #[test]
    fn a_failed_probe_blocks_enablement_and_suspends_an_existing_sandbox() -> Test {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("project");
        std::fs::create_dir(&path)?;
        let desktop = Desktop::new(super::super::test_client(temp.path()));
        let project = desktop.access.remember_project(&path)?;
        let initial = desktop.preferences()?.data;
        let mut values = initial.values;
        values.startup = StartupMode::Checked;
        desktop.save_preferences(&initial.revision, values)?;
        let revision = desktop.preferences()?.data.revision;
        let start = |mode| Action::Start {
            project: project.clone(),
            mode,
            model_choice: None,
            plan: None,
            text: "check".into(),
            who: ExecutorId::Native,
            selection: None,
        };
        assert!(desktop.guard_window(&start(GrantMode::Each)).is_ok());
        for failed in 0..=4 {
            let mut checks = [true; 4];
            let report = if let Some(probe) = checks.get_mut(failed) {
                *probe = false;
                Onboarding {
                    checks: Some(checks),
                    missing: None,
                    ..Default::default()
                }
            } else {
                Onboarding {
                    checks: None,
                    missing: Some(Missing::Inconclusive),
                    ..Default::default()
                }
            };
            *desktop.tasks.readiness.lock().map_err(|_| "locked")? = report;
            assert!(desktop.guard_window(&start(GrantMode::Read)).is_ok());
            assert!(desktop.guard_window(&start(GrantMode::Each)).is_err());
            assert!(
                desktop
                    .finish_setup(&revision, Some(&project), StartupMode::Checked, true)
                    .is_err()
            );
            assert!(desktop.knowledge_review(&project)?.data.is_none());
        }
        assert!(desktop.inspect_sandbox(Some("unknown")).is_err());
        assert!(desktop.guard_window(&start(GrantMode::Each)).is_err());
        assert!(desktop.guard_window(&start(GrantMode::Read)).is_ok());
        assert!(
            desktop
                .finish_setup(&revision, Some(&project), StartupMode::ReadOnly, true)
                .is_err()
        );
        assert_eq!(desktop.preferences()?.data.revision, revision);
        Ok(())
    }

    #[test]
    fn neither_preferences_nor_an_unprobed_setup_can_grant_commands() -> Test {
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
        forged.startup = StartupMode::Checked;
        assert!(matches!(
            client.act(Action::Configure {
                revision: prefs.revision.clone(),
                values: forged
            }),
            ActionResult::Refused { .. }
        ));
        assert!(
            client
                .finish_setup(&prefs.revision, Some(&id), StartupMode::Checked, false)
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
                sandbox: Some("s".into()),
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
