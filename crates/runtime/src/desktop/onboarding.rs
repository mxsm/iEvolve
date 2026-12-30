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
    Checked,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum Missing {
    Wsl,
    Python,
    Bubblewrap,
    Inconclusive,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Onboarding {
    pub missing: Option<Missing>,
    pub checks: Option<[bool; 4]>,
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

    pub(super) fn inspect_sandbox(&self) -> Result<ActionResult, Refusal> {
        use ievolve_sandbox::Fault;
        let mut state = self
            .tasks
            .readiness
            .try_lock()
            .map_err(|_| refused("session_busy"))?;
        *state = Onboarding::default();
        match ievolve_sandbox::assess() {
            Ok(result) => {
                state.checks = Some([
                    result.desktop_blocked,
                    result.ssh_blocked,
                    result.network_blocked,
                    result.edit_allowed,
                ])
            }
            Err(fault) => {
                state.missing = Some(match fault {
                    Fault::Wsl => Missing::Wsl,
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
        read_only: bool,
    ) -> Result<ActionResult, Refusal> {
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
        if read_only {
            values.startup = StartupMode::ReadOnly;
            values.executor = ExecutorId::Native;
            values.mode = GrantMode::Read;
        } else {
            let project = project.ok_or_else(|| refused("project_unavailable"))?;
            let path = selected.ok_or_else(|| refused("project_unavailable"))?;
            if self.onboarding()?.data.checks != Some([true; 4]) {
                return Err(refused("sandbox_unavailable"));
            }
            let _review = self.acquire_review(project)?;
            let message = format!(
                "Project {path:?}\nAll four sandbox checks passed. Allow choosing task modes beyond read-only for all projects. Existing project permissions and approval requirements still apply."
            );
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
                .review("Finish sandbox setup?", &message)
                .map_err(reason)?
            {
                return Err(refused("approval_declined"));
            }
            if self.onboarding()?.data.checks != Some([true; 4])
                || self.access.recent_project(project).map_err(reason)? != path
            {
                return Ok(ActionResult::Stale);
            }
            values.startup = StartupMode::Checked;
        }
        self.save_preferences(revision, values)
    }

    /// The shell also applies this check to actions with a native window or file picker.
    pub fn guard(&self, action: &Action) -> Result<(), Refusal> {
        if matches!(
            action,
            Action::Interrupt { .. }
                | Action::Updates { .. }
                | Action::InspectSandbox {}
                | Action::FinishSetup { .. }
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
        if self.access.preferences().map_err(reason)?.startup != StartupMode::ReadOnly {
            return Ok(());
        }
        match action {
            Action::Start {
                who: ExecutorId::Native,
                mode: GrantMode::Read,
                ..
            }
            | Action::OpenPreview { sandbox: None, .. } => Ok(()),
            Action::Message { id, .. }
            | Action::CitePreview { id, .. }
            | Action::Comment { id, .. }
            | Action::Queue { id, .. }
            | Action::Answer { id, .. } => {
                let session = self.session(id)?.data.data;
                if session.who == ExecutorId::Native && matches!(session.mode, GrantMode::Read) {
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
            Action::InspectSandbox {}
                | Action::FinishSetup { .. }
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
        use std::time::{Duration, Instant};
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("shop");
        std::fs::create_dir(&path)?;
        let access = super::super::test_client(temp.path());
        let project = access.remember_project(&path)?;
        let desktop = Desktop::new(access.clone()).with_prompts(super::super::Prompts::default());
        desktop.finish_setup(&desktop.preferences()?.data.revision, None, true)?;
        desktop.inspect_sandbox()?;
        assert_eq!(desktop.onboarding()?.data.checks, Some([true; 4]));
        for allow in [false, true] {
            let client = desktop.clone();
            let pending = Action::FinishSetup {
                revision: desktop.preferences()?.data.revision,
                project: Some(project.clone()),
                read_only: false,
            };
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
            assert_eq!(matches!(result, ActionResult::Done { .. }), allow);
            let saved = Desktop::new(access.clone()).preferences()?.data.values;
            assert_eq!(
                saved.startup,
                if allow {
                    StartupMode::Checked
                } else {
                    StartupMode::ReadOnly
                }
            );
            assert!(matches!(saved.mode, GrantMode::Read));
            assert!(!access.check_consent(&path));
        }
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
                .finish_setup(&prefs.revision, Some(&id), false)
                .is_err()
        );
        assert!(matches!(
            client.finish_setup(&prefs.revision, Some(&id), true)?,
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
