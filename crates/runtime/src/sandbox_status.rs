//! Local diagnostics contain no project text, tool paths, raw output or keys.
use crate::{AccessError, Assessment, CloudAccess, Fault};
use std::path::Path;

/// Isolation is mandatory for every command, independently of who approves it.
pub const SANDBOX_MODE: &str = "required";

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub enum SandboxBackend {
    WindowsMxc,
    LinuxBubblewrap,
    Unsupported,
}

impl SandboxBackend {
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::WindowsMxc
        } else if cfg!(target_os = "linux") {
            Self::LinuxBubblewrap
        } else {
            Self::Unsupported
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::WindowsMxc => "Windows MXC",
            Self::LinuxBubblewrap => "Linux Bubblewrap",
            Self::Unsupported => "Unsupported",
        }
    }

    pub fn shell(self) -> Option<&'static str> {
        match self {
            Self::WindowsMxc => Some("Windows PowerShell"),
            Self::LinuxBubblewrap => Some("/bin/sh"),
            Self::Unsupported => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ToolReadiness {
    Checked { active: usize, omitted: usize },
    NeedsReview,
    ProjectConflict,
    Unavailable,
    Unchecked,
}

#[derive(Clone, Copy, Debug)]
pub struct SandboxStatus {
    pub assessment: Result<Assessment, Fault>,
    pub tools: ToolReadiness,
}

impl SandboxStatus {
    /// Always refresh the fixed local probes. Never start a model request or
    /// run a command supplied by the user, a project or a tool installation.
    pub fn inspect(client: Option<&CloudAccess>, project: &Path) -> Self {
        let assessment = ievolve_sandbox::assess();
        let tools = if !assessment.is_ok_and(|a| a.passed()) {
            ToolReadiness::Unchecked
        } else if let Some(client) = client {
            Self::check_tools(client, project)
        } else {
            ToolReadiness::Unavailable
        };
        Self { assessment, tools }
    }

    pub(crate) fn check_tools(client: &CloudAccess, project: &Path) -> ToolReadiness {
        let grant = match client.command_tools(project) {
            Ok(grant) => grant,
            Err(AccessError::ToolsChanged) => return ToolReadiness::NeedsReview,
            Err(_) => return ToolReadiness::Unavailable,
        };
        if ievolve_sandbox::ProjectSandbox::new(project, &grant)
            .check_paths()
            .is_err()
        {
            return ToolReadiness::ProjectConflict;
        }
        // Linux can omit a missing optional mount. Windows grants must all
        // remain bound to their approved directories in command_tools.
        let omitted = if ievolve_sandbox::HAS_LINUX_BRIDGE && !grant.is_empty() {
            match ievolve_sandbox::unusable_tools(&grant) {
                Ok(paths) if paths.len() <= grant.len() => paths.len(),
                _ => return ToolReadiness::Unavailable,
            }
        } else {
            0
        };
        ToolReadiness::Checked {
            active: grant.len() - omitted,
            omitted,
        }
    }

    pub fn reason(self) -> Option<&'static str> {
        Some(match self.assessment {
            Err(Fault::Windows) => "windows_container_unavailable",
            Err(Fault::Unsupported) => "unsupported_platform",
            Err(Fault::Python) => "python_missing",
            Err(Fault::Bubblewrap) => "bubblewrap_missing",
            Err(Fault::Inconclusive) => "inconclusive",
            Ok(a) if !a.passed() => "probe_failed",
            Ok(_) => match self.tools {
                ToolReadiness::Checked { .. } => return None,
                ToolReadiness::NeedsReview => "sandbox_tools_changed",
                ToolReadiness::ProjectConflict => "project_path_conflict",
                ToolReadiness::Unavailable | ToolReadiness::Unchecked => {
                    "sandbox_tools_unavailable"
                }
            },
        })
    }

    pub fn ready(self) -> bool {
        self.reason().is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_evidence_and_failed_probes_never_become_ready() {
        let mut status = SandboxStatus {
            assessment: Err(Fault::Inconclusive),
            tools: ToolReadiness::Unchecked,
        };
        assert_eq!(status.reason(), Some("inconclusive"));
        let mut assessment = Assessment {
            network_blocked: false,
            edit_allowed: true,
            desktop_blocked: true,
            ssh_blocked: true,
        };
        status.assessment = Ok(assessment);
        assert_eq!(status.reason(), Some("probe_failed"));
        assessment.network_blocked = true;
        status.assessment = Ok(assessment);
        assert!(!status.ready());
        status.tools = ToolReadiness::NeedsReview;
        assert_eq!(status.reason(), Some("sandbox_tools_changed"));
        status.tools = ToolReadiness::Checked {
            active: 0,
            omitted: 0,
        };
        assert!(status.ready());
    }

    #[cfg(windows)]
    #[test]
    fn an_overlapping_project_or_changed_tool_is_detected_before_dispatch()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = crate::toolchains::tool_fixture()?;
        let client = crate::desktop::test_client(temp.path());
        let root = temp.path().join("project");
        let tools = root.join("tools");
        std::fs::create_dir_all(&tools)?;
        client.set_sandbox_tools(&root, &[tools.to_string_lossy().into_owned()])?;
        assert_eq!(
            SandboxStatus::check_tools(&client, &root),
            ToolReadiness::ProjectConflict
        );
        std::fs::rename(&tools, root.join("old"))?;
        assert_eq!(
            SandboxStatus::check_tools(&client, &root),
            ToolReadiness::NeedsReview
        );
        Ok(())
    }
}
