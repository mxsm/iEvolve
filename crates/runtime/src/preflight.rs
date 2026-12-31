//! Read-only diagnostics for a fresh set of project checks. No session,
//! approval, attestation or check result is created by this module.
mod commands;
use crate::{AccessError, CloudAccess, terminal, verification};
use ievolve_commands::SnapshotStats;
use ievolve_core::Check;
use ievolve_store::credentials::CredentialError;
use ievolve_tools::{Project, ScanStats};
use serde::Serialize;
use serde_json::Value;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub enum CommandBackend {
    PowerShell,
    PosixShell,
    Unsupported,
}

impl CommandBackend {
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::PowerShell
        } else if cfg!(target_os = "linux") {
            Self::PosixShell
        } else {
            Self::Unsupported
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PowerShell => "Windows PowerShell",
            Self::PosixShell => "Linux /bin/sh",
            Self::Unsupported => "Unsupported",
        }
    }

    pub fn shell(self) -> Option<&'static str> {
        match self {
            Self::PowerShell => Some("Windows PowerShell"),
            Self::PosixShell => Some("/bin/sh"),
            Self::Unsupported => None,
        }
    }
}

fn command_reason(client: Option<&CloudAccess>, project: &Path) -> Option<&'static str> {
    if CommandBackend::current() == CommandBackend::Unsupported {
        return Some("unsupported_platform");
    }
    let Some(client) = client else {
        return Some("command_tools_unavailable");
    };
    let grant = match client.command_tools(project) {
        Ok(grant) => grant,
        Err(AccessError::ToolsChanged) => return Some("command_tools_changed"),
        Err(_) => return Some("command_tools_unavailable"),
    };
    ievolve_commands::ProjectCommands::new(project, &grant)
        .check_paths()
        .err()
        .map(|_| "project_path_conflict")
}

type Files = Vec<(String, String)>;

#[derive(Debug, Serialize)]
pub struct CheckInput {
    pub shell: &'static str,
    pub program: Option<&'static str>,
    pub availability: &'static str,
    pub dependencies: &'static str,
}

#[derive(Debug, Serialize)]
pub struct SnapshotInput {
    pub files: usize,
    pub bytes: usize,
    pub path_bytes: usize,
    pub longest_path_bytes: usize,
    pub blocked_by: Option<&'static str>,
}

impl From<SnapshotStats> for SnapshotInput {
    fn from(stats: SnapshotStats) -> Self {
        Self {
            files: stats.files,
            bytes: stats.bytes,
            path_bytes: stats.path_bytes,
            longest_path_bytes: stats.longest_path_bytes,
            blocked_by: stats.blocked_by,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct VerificationPreflight {
    pub scope: &'static str,
    pub verified: bool,
    pub backend: CommandBackend,
    pub command_reason: Option<&'static str>,
    pub redaction_available: bool,
    pub available_tools: Option<Vec<&'static str>>,
    pub scan_limits: Value,
    pub scan: Option<ScanStats>,
    pub snapshot_limits: Value,
    pub snapshot: Option<SnapshotInput>,
    pub configuration: &'static str,
    pub checks: Vec<CheckInput>,
    pub readiness: &'static str,
}

impl VerificationPreflight {
    pub fn inspect(client: Option<&CloudAccess>, project: &Path, extra: &[Check]) -> Self {
        let reason = command_reason(client, project);
        let programs = client
            .filter(|_| reason.is_none())
            .and_then(|client| commands::programs(client, project));
        Self::measure(client, project, extra, reason, programs)
    }

    fn measure(
        client: Option<&CloudAccess>,
        project: &Path,
        extra: &[Check],
        command_reason: Option<&'static str>,
        available_tools: Option<Vec<&'static str>>,
    ) -> Self {
        let mut report = Self {
            scope: "permitted_project_text",
            verified: false,
            redaction_available: false,
            backend: CommandBackend::current(),
            command_reason,
            available_tools,
            scan_limits: ScanStats::limits(),
            scan: None,
            snapshot_limits: SnapshotStats::limits(),
            snapshot: None,
            configuration: "access_unavailable",
            checks: vec![],
            readiness: "blocked",
        };
        let Some(client) = client else { return report };
        // A headless host may have no credential service. It can still
        // measure the local walk. Never dispatch these provisional inputs.
        let key = match client.credentials.redaction_key() {
            Ok(key) => Some(key),
            Err(CredentialError::Missing) => Some("".into()),
            Err(_) => None,
        };
        report.redaction_available = key.is_some();
        let key = key.unwrap_or_else(|| "".into());
        let mut scan = ScanStats::default();
        let files = Project::open(project).and_then(|root| {
            let rules = terminal::policy(root.root())?;
            terminal::stage_measured(&root, &rules, &key, &mut scan)
        });
        if let Ok(files) = &files {
            report.snapshot = Some(SnapshotStats::inspect(files).into());
        } else {
            scan.blocked_by.get_or_insert("project_unavailable");
        }
        report.scan = Some(scan);
        let configured = verification::configured(project, true, extra, &key)
            .and_then(|checks| ievolve_supervisor::fresh_checks(&checks, extra));
        let Ok(checks) = configured else {
            report.configuration = "invalid_checks";
            return report;
        };
        if checks.is_empty() {
            report.configuration = "no_checks";
            return report;
        }
        report.configuration = "configured";
        report.checks = checks
            .iter()
            .map(|check| {
                commands::inspect(
                    check,
                    report.available_tools.as_deref(),
                    files.as_ref().ok(),
                )
            })
            .collect();
        if report.command_reason.is_some()
            || report
                .snapshot
                .as_ref()
                .is_none_or(|s| s.blocked_by.is_some())
            || report.checks.iter().any(|c| {
                matches!(c.availability, "missing" | "shell_mismatch")
                    || !matches!(c.dependencies, "none" | "unknown")
            })
        {
            return report;
        }
        report.readiness = if report.redaction_available
            && report
                .checks
                .iter()
                .all(|c| c.availability == "available" && c.dependencies == "none")
        {
            "eligible"
        } else {
            "unknown"
        };
        report
    }
}

#[cfg(test)]
mod tests;
