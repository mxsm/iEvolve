use ievolve_runtime::{CloudAccess, VerificationPreflight};
use std::{error::Error, path::Path};

pub(super) fn run(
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
            "Local commands        {} · {}",
            report.backend.label(),
            report.command_reason.unwrap_or("ready")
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
        "Tools on command PATH {}",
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
    if report.command_reason.is_some() {
        lines.push("Review your local tool folders with ievolve tools status.".into());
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
        lines.push("Review the native shell, tool folders and dependencies. Installed project packages are filtered.".into());
    }
    lines.push("No project check ran. Run the required checks on the actual candidate.".into());
    lines.join("\n")
}
