//! The choices for a task, shared by the interface and by commands. Values come
//! from the user's arguments, keys and personal preferences only. No project
//! file can set them.
use crate::{CloudAccess, Control, Limits, PermissionMode, SessionOptions, Writes};
use ievolve_core::{Check, RunError};
use std::path::{Path, PathBuf};

/// What the user can choose for the next message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionMode {
    Ask,
    Auto,
    Plan,
    ReadOnly,
}

impl SessionMode {
    pub const ALL: [Self; 4] = [Self::Ask, Self::Auto, Self::Plan, Self::ReadOnly];

    pub fn name(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Auto => "auto",
            Self::Plan => "plan",
            Self::ReadOnly => "read-only",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.name() == name)
    }
}

impl From<PermissionMode> for SessionMode {
    fn from(mode: PermissionMode) -> Self {
        match mode {
            PermissionMode::ReadOnly => Self::ReadOnly,
            PermissionMode::Ask => Self::Ask,
            PermissionMode::Auto => Self::Auto,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchOptions {
    /// Permissions for ordinary work, and for a plan once it is approved.
    pub mode: PermissionMode,
    /// Permissions for commands while planning. `None` means ordinary work.
    pub plan: Option<PermissionMode>,
    /// Allow commands without saving their file changes.
    pub discard_changes: bool,
    pub denied: Vec<PathBuf>,
    pub checks: Vec<Check>,
    pub remove_checks: Vec<String>,
    pub without_packs: bool,
    pub limits: Limits,
}

impl Default for LaunchOptions {
    fn default() -> Self {
        Self {
            mode: PermissionMode::ReadOnly,
            plan: None,
            discard_changes: false,
            denied: vec![],
            checks: vec![],
            remove_checks: vec![],
            without_packs: false,
            limits: crate::DEFAULT_LIMITS,
        }
    }
}

impl LaunchOptions {
    pub fn session_mode(&self) -> SessionMode {
        match self.plan {
            Some(_) => SessionMode::Plan,
            None => self.mode.into(),
        }
    }

    /// Change the mode for the next message. Planning keeps the current way of
    /// confirming commands. Work that follows a plan never starts in read-only.
    pub fn choose(&mut self, mode: SessionMode) {
        self.plan = None;
        self.mode = match mode {
            SessionMode::ReadOnly => PermissionMode::ReadOnly,
            SessionMode::Ask => PermissionMode::Ask,
            SessionMode::Auto => PermissionMode::Auto,
            SessionMode::Plan => {
                if self.mode == PermissionMode::ReadOnly {
                    self.mode = PermissionMode::Ask;
                }
                self.plan = Some(self.mode);
                self.mode
            }
        };
    }

    /// The options for one message. Approving a plan always starts work.
    pub fn turn<'a>(&self, approve_plan: bool) -> SessionOptions<'a> {
        let plan = self.plan.filter(|_| !approve_plan);
        let mode = plan.unwrap_or(self.mode);
        SessionOptions {
            id: None,
            limits: self.limits,
            record: None,
            mode,
            writes: if self.discard_changes || mode == PermissionMode::ReadOnly {
                Writes::Disabled
            } else {
                Writes::Project {
                    denied: self.denied.clone(),
                }
            },
            checks: self.checks.clone(),
            remove_checks: self.remove_checks.clone(),
            plan: plan.is_some(),
            approve_plan,
            user: None,
        }
    }

    /// Requirements stay in the session after the first message that sets them.
    pub fn requirements_saved(&mut self) {
        self.checks.clear();
        self.remove_checks.clear();
    }

    pub fn control(&self, control: Control) -> Control {
        if self.without_packs {
            control.without_packs()
        } else {
            control
        }
    }
}

/// Where a session stands with its plan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PlanState {
    #[default]
    None,
    /// The model still has to finish a proposal.
    Drafting,
    /// This proposal waits for the user.
    Proposed(String),
}

impl CloudAccess {
    /// The mode for a new session in the interface. Only a mode that the user
    /// saved replaces the default, which asks before each change and command.
    pub fn interface_mode(&self) -> Result<PermissionMode, RunError> {
        let saved = self.consent.preferences().map_err(|_| RunError {
            code: "invalid_preferences".into(),
        })?;
        let explicit = saved
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|value| value.get("mode").is_some());
        if !explicit {
            return Ok(PermissionMode::Ask);
        }
        use crate::desktop::GrantMode;
        Ok(match self.preferences()?.mode {
            GrantMode::Read => PermissionMode::ReadOnly,
            GrantMode::Each => PermissionMode::Ask,
            GrantMode::Auto => PermissionMode::Auto,
        })
    }

    pub fn plan_state(&self, project: &Path, id: &str) -> Result<PlanState, RunError> {
        let session = self.stored_session(project, id)?;
        Ok(match session.pending_plan() {
            Some(text) => PlanState::Proposed(text.to_owned()),
            None if session.in_plan() => PlanState::Drafting,
            None => PlanState::None,
        })
    }

    /// End planning because the user chose another mode. The proposal is not
    /// approved, so later work cannot refer to an approval.
    pub fn leave_plan(&self, project: &Path, id: &str) -> Result<(), RunError> {
        let root = self.root(project)?;
        let _lease = self.control_for(&root, id)?;
        let mut session = self.stored_session(project, id)?;
        if session.in_plan() {
            session.leave_plan()?;
        }
        Ok(())
    }

    fn root(&self, project: &Path) -> Result<PathBuf, RunError> {
        self.consent
            .state_root(project, false)
            .map_err(|_| RunError {
                code: "session_missing".into(),
            })
    }

    fn stored_session(
        &self,
        project: &Path,
        id: &str,
    ) -> Result<ievolve_supervisor::Session, RunError> {
        ievolve_supervisor::Session::open(&self.root(project)?, &*self.credentials, Some(id))
    }
}

/// Why commands and edits are unavailable. It takes about a second.
pub fn sandbox_fault() -> Option<crate::Fault> {
    if ievolve_sandbox::self_check().is_ok() {
        return None;
    }
    match ievolve_sandbox::assess() {
        Err(fault) => Some(fault),
        Ok(_) => Some(crate::Fault::Inconclusive),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planning_never_writes_and_approval_keeps_the_mode_for_work() {
        use PermissionMode::{Ask, Auto, ReadOnly};
        for (start, planning, work) in [(ReadOnly, Ask, Ask), (Ask, Ask, Ask), (Auto, Auto, Auto)] {
            let mut launch = LaunchOptions {
                mode: start,
                denied: vec!["deploy".into()],
                ..Default::default()
            };
            launch.choose(SessionMode::Plan);
            assert_eq!(launch.session_mode(), SessionMode::Plan);
            let draft = launch.turn(false);
            assert_eq!((draft.mode, draft.plan), (planning, true));
            let approved = launch.turn(true);
            assert_eq!((approved.mode, approved.plan), (work, false));
            assert!(approved.approve_plan);
            assert!(matches!(
                approved.writes,
                Writes::Project { denied } if denied == [Path::new("deploy")]
            ));
        }
    }

    #[test]
    fn read_only_and_discarded_changes_disable_writes() {
        let mut launch = LaunchOptions::default();
        assert!(matches!(launch.turn(false).writes, Writes::Disabled));
        launch.choose(SessionMode::Auto);
        assert!(matches!(launch.turn(false).writes, Writes::Project { .. }));
        launch.discard_changes = true;
        assert!(matches!(launch.turn(false).writes, Writes::Disabled));
        for mode in SessionMode::ALL {
            assert_eq!(SessionMode::parse(mode.name()), Some(mode));
        }
        assert_eq!(SessionMode::parse("unsafe"), None);
    }
}
