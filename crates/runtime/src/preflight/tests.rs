use super::*;
use std::fs;
type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn check(command: &str) -> Check {
    Check {
        requirement: "private-requirement".into(),
        command: command.into(),
        shell: ievolve_core::CheckShell::native(),
    }
}

#[test]
fn incomplete_or_missing_dependencies_never_issue_evidence() -> Result {
    let temp = tempfile::tempdir()?;
    let client = crate::desktop::test_client(temp.path());
    let root = temp.path().join("project");
    fs::create_dir_all(root.join("node_modules"))?;
    fs::write(root.join("node_modules/private-path"), "private-body")?;
    fs::write(
        root.join("package.json"),
        r#"{"devDependencies":{"private-library":"1.2.3"}}"#,
    )?;
    fs::write(
        root.join(verification::CONFIG),
        serde_json::to_vec(&[check("npm test")])?,
    )?;
    let probe =
        |programs| VerificationPreflight::measure(Some(&client), &root, &[], None, programs);
    let report = probe(Some(vec!["npm"]));
    assert_eq!(report.configuration, "configured");
    assert_eq!(report.readiness, "blocked");
    assert_eq!(report.checks[0].dependencies, "node_modules_filtered");
    assert_eq!(report.scan.ok_or("scan")?.build_entries, 1);
    assert!(!serde_json::to_string(&report)?.contains("private-"));
    assert_eq!(probe(Some(vec![])).checks[0].availability, "missing");
    fs::remove_file(root.join(verification::CONFIG))?;
    assert_eq!(probe(None).configuration, "no_checks");
    let inspect = |command: &str, reason, programs| {
        VerificationPreflight::measure(Some(&client), &root, &[check(command)], reason, programs)
    };
    for command in ["cargo test", "npm test && exit 0", "private-executable"] {
        let report = inspect(command, None, Some(vec!["npm"]));
        assert_ne!(report.readiness, "eligible");
        assert!(!report.verified);
        assert!(!serde_json::to_string(&report)?.contains("private-"));
    }
    assert_eq!(
        inspect("npm ci", None, Some(vec!["npm"])).checks[0].dependencies,
        "missing_npm_lock"
    );
    fs::write(root.join("Cargo.toml"), "[workspace]")?;
    assert_eq!(
        inspect("cargo test --locked", None, Some(vec!["cargo"])).checks[0].dependencies,
        "missing_cargo_lock"
    );
    fs::write(root.join("Cargo.lock"), "# test")?;
    assert_eq!(
        inspect("cargo test --locked", None, Some(vec!["cargo"])).readiness,
        "unknown"
    );
    assert_eq!(inspect("exit 0", None, None).readiness, "unknown");
    let disabled = inspect("exit 0", Some("unsupported_platform"), None);
    assert_eq!(disabled.readiness, "blocked");
    assert_eq!(disabled.command_reason, Some("unsupported_platform"));
    let ready = inspect("exit 0", None, Some(vec![]));
    assert_eq!(ready.readiness, "eligible");
    assert!(!ready.verified);
    fs::write(root.join("large"), vec![b'0'; 1024 * 1024 + 1])?;
    let limited = inspect("exit 0", None, Some(vec![]));
    assert_eq!(limited.readiness, "blocked");
    assert_eq!(limited.scan.ok_or("scan")?.blocked_by, Some("file_bytes"));
    assert!(limited.snapshot.is_none());
    assert!(!limited.verified);
    fs::write(root.join(verification::CONFIG), "private-command")?;
    assert_eq!(probe(None).configuration, "invalid_checks");
    Ok(())
}

#[test]
#[ignore = "requires the native runner"]
fn preflight_never_runs_project_code_or_changes_permissions() -> Result {
    let temp = tempfile::tempdir()?;
    let client = crate::desktop::test_client(temp.path());
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    let dangerous = check("echo private-command > marker");
    let report = VerificationPreflight::inspect(Some(&client), &root, &[dangerous]);
    assert_eq!(report.command_reason, None);
    assert_eq!(report.readiness, "unknown");
    assert!(report.available_tools.is_some());
    assert!(!report.verified);
    assert_eq!(fs::read_dir(&root)?.count(), 0);
    assert!(!temp.path().join("state").exists());
    let simple = check("exit 0");
    let ready = VerificationPreflight::inspect(Some(&client), &root, std::slice::from_ref(&simple));
    assert_eq!(ready.readiness, "eligible", "{ready:?}");
    assert!(!ready.verified);
    let (update, _) = ievolve_commands::ProjectCommands::new(&root, &[]).run(
        vec![],
        &simple.command,
        false,
        std::time::Duration::from_secs(10),
        || false,
    )?;
    assert_eq!(update.status, Some(0));
    Ok(())
}
