use ievolve_runtime::{
    CloudAccess, SANDBOX_MODE, SandboxBackend, SandboxStatus, ToolReadiness, VerificationPreflight,
};
use serde_json::{Value, json};
use std::{error::Error, path::Path};

pub(super) fn status(project: &Path, json: bool) -> Result<(), Box<dyn Error>> {
    let client = CloudAccess::system().ok();
    let report = SandboxStatus::inspect(client.as_ref(), project);
    if json {
        println!("{}", data(report));
    } else {
        println!("{}", describe(report));
    }
    Ok(())
}

pub(super) fn preflight(
    project: &Path,
    extra: &[ievolve_core::Check],
    json: bool,
) -> Result<(), Box<dyn Error>> {
    let client = CloudAccess::system().ok();
    let report = VerificationPreflight::inspect(client.as_ref(), project, extra);
    if json {
        println!("{}", serde_json::to_string(&report)?);
    } else {
        println!("{}", describe_inputs(&report));
    }
    Ok(())
}

fn describe_inputs(report: &VerificationPreflight) -> String {
    let mut lines = vec![
        format!(
            "Verification inputs   {} · permitted text only · unverified",
            report.readiness
        ),
        format!(
            "Sandbox               {} · {}",
            report.backend.label(),
            report.sandbox_reason.unwrap_or("ready")
        ),
        format!("Check configuration   {}", report.configuration),
    ];
    if let Some(scan) = report.scan {
        let limits = &report.scan_limits;
        lines.push(format!(
            "Project scan          {} · {}/{} entries · {}/{} B · {}/{} ms",
            scan.blocked_by.unwrap_or("within limits"),
            scan.entries,
            limits["entries"],
            scan.bytes,
            limits["bytes_exclusive"],
            scan.elapsed_ms,
            limits["time_ms_exclusive"]
        ));
        lines.push(format!(
            "Largest file          {}/{} B · longest path {}/{} B · depth {}/{}",
            scan.largest_file_bytes,
            limits["file_bytes"],
            scan.longest_path_bytes,
            limits["path_bytes"],
            scan.depth,
            limits["depth"]
        ));
        lines.push(format!(
            "Filtered entries      {} including {} build or dependency names",
            scan.filtered, scan.build_entries
        ));
        if scan.blocked_by.is_some() {
            lines.push(
                "Check ignore rules and permissions. Try a smaller self-contained project.".into(),
            );
        }
    }
    if let Some(input) = &report.snapshot {
        let limits = &report.snapshot_limits;
        lines.push(format!(
            "Command snapshot      {} · {}/{} files · {}/{} B · paths {}/{} B",
            input.blocked_by.unwrap_or("within limits"),
            input.files,
            limits["files"],
            input.bytes,
            limits["bytes"],
            input.path_bytes,
            limits["path_bytes"]
        ));
        if input.blocked_by.is_some() {
            lines.push("Reduce the input count or path lengths. Check only an independently testable scope.".into());
        }
    } else {
        lines.push("Command snapshot      unavailable".into());
    }
    lines.push(format!(
        "Tools on sandbox PATH {}",
        match &report.available_tools {
            Some(tools) if tools.is_empty() => "none of the probed tools".into(),
            Some(tools) => tools.join(", "),
            None => "unknown".into(),
        }
    ));
    for (index, check) in report.checks.iter().enumerate() {
        lines.push(format!(
            "Check {} · {} · {} {} · offline inputs {}",
            index + 1,
            check.shell,
            check.program.unwrap_or("unclassified"),
            check.availability,
            check.dependencies
        ));
    }
    if report.sandbox_reason.is_some() {
        lines.push("Run ievolve sandbox status for isolation and tool folder diagnostics.".into());
    }
    if !report.redaction_available {
        lines.push(
            "Credential service unavailable. Input sizes and configuration are provisional.".into(),
        );
    }
    if report.configuration != "configured" {
        lines.push(
            "Review ievolve-checks.json, local redaction access and --check NAME=COMMAND.".into(),
        );
    }
    if report
        .checks
        .iter()
        .any(|c| c.availability != "available" || c.dependencies != "none")
    {
        lines.push("Review the native shell, sandbox tools and offline dependencies. Installed project packages are filtered.".into());
    }
    lines.push("No project check ran. Run the required checks on the actual candidate.".into());
    lines.join("\n")
}

fn data(status: SandboxStatus) -> Value {
    let backend = SandboxBackend::current();
    let probes = status.assessment.ok().map(|a| {
        json!({
            "desktop_blocked": a.desktop_blocked,
            "private_read_blocked": a.ssh_blocked,
            "network_blocked": a.network_blocked,
            "copy_edit_allowed": a.edit_allowed,
        })
    });
    json!({
        "mode": SANDBOX_MODE,
        "backend": backend,
        "shell": backend.shell(),
        "host_fallback": false,
        "direct_network": false,
        "linux_bridge": backend == SandboxBackend::LinuxBubblewrap,
        "probes": probes,
        "tools": status.tools,
        "ready": status.ready(),
        "reason": status.reason(),
    })
}

fn describe(status: SandboxStatus) -> String {
    let backend = SandboxBackend::current();
    let ready = if status.ready() {
        "ready"
    } else {
        "unavailable"
    };
    let mut lines = vec![
        format!("Command isolation     {SANDBOX_MODE} · no host fallback"),
        format!(
            "Backend               {} · {}",
            backend.label(),
            backend.shell().unwrap_or("no shell")
        ),
        format!("Isolated commands     {ready}"),
        "Direct network        denied by policy".into(),
    ];
    if let Ok(a) = status.assessment {
        for (key, passed, expected) in [
            ("Desktop write probe", a.desktop_blocked, "blocked"),
            ("Private read probe", a.ssh_blocked, "blocked"),
            ("Network probe", a.network_blocked, "blocked"),
            ("Copy edit probe", a.edit_allowed, "allowed"),
        ] {
            lines.push(format!(
                "{key:<22}{}",
                if passed { expected } else { "FAILED" }
            ));
        }
    } else {
        lines.push("Local probes          no verified result".into());
    }
    let bridge = match backend {
        SandboxBackend::LinuxBubblewrap => "supported with separate approval",
        _ => "unavailable",
    };
    lines.push(format!("Linux bridge          {bridge}"));
    let tools = match status.tools {
        ToolReadiness::Checked { active, omitted } => {
            format!("{active} active · {omitted} omitted")
        }
        ToolReadiness::NeedsReview => "review with ievolve sandbox tools set or clear".into(),
        ToolReadiness::ProjectConflict => {
            "check the local project path and avoid overlapping tool folders".into()
        }
        ToolReadiness::Unavailable => "check access to the saved tool configuration".into(),
        ToolReadiness::Unchecked => "not checked".into(),
    };
    lines.push(format!("Tool folders          {tools}"));
    if let Some(reason) = status.reason() {
        lines.push(format!("Reason                {reason}"));
        if let Err(fault) = status.assessment {
            let (message, suggestion) = crate::doctor::explain(fault);
            lines.push(format!("{message}. {suggestion}"));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ievolve_runtime::{Assessment, Fault};

    #[test]
    fn the_report_separates_policy_evidence_and_tool_readiness() {
        let mut status = SandboxStatus {
            assessment: Err(Fault::Inconclusive),
            tools: ToolReadiness::Unchecked,
        };
        let missing = data(status);
        assert_eq!(missing["mode"], "required");
        assert_eq!(missing["ready"], false);
        assert_eq!(missing["host_fallback"], false);
        assert_eq!(missing["direct_network"], false);
        assert_eq!(missing["probes"], Value::Null);
        assert!(describe(status).contains("no verified result"));
        status.assessment = Ok(Assessment {
            desktop_blocked: true,
            ssh_blocked: true,
            network_blocked: false,
            edit_allowed: true,
        });
        assert_eq!(data(status)["probes"]["network_blocked"], false);
        assert_eq!(data(status)["reason"], "probe_failed");
        assert!(describe(status).contains("FAILED"));
        if let Ok(a) = &mut status.assessment {
            a.network_blocked = true;
        }
        status.tools = ToolReadiness::NeedsReview;
        assert_eq!(data(status)["ready"], false);
        assert_eq!(data(status)["reason"], "sandbox_tools_changed");
        assert!(describe(status).contains("tools set"));
        status.tools = ToolReadiness::Checked {
            active: 1,
            omitted: 0,
        };
        let good = data(status);
        assert_eq!(good["ready"], true);
        assert_eq!(good["probes"]["network_blocked"], true);
        assert_eq!(good["tools"]["active"], 1);
        assert_eq!(good["reason"], Value::Null);
    }
}
