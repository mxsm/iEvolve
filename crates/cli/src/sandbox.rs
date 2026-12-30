use ievolve_runtime::{CloudAccess, SANDBOX_MODE, SandboxBackend, SandboxStatus, ToolReadiness};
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
