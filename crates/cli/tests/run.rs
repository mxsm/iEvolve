use std::process::Command;

#[test]
fn missing_consent_stops_run_without_output_or_project_changes() -> std::io::Result<()> {
    let home = tempfile::tempdir()?;
    let project = tempfile::tempdir()?;
    let result = Command::new(env!("CARGO_BIN_EXE_ievolve"))
        .current_dir(project.path())
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .args(["run", "--json", "What does the parser do?"])
        .output()?;
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    let err = String::from_utf8_lossy(&result.stderr);
    assert!(
        err.contains("project_consent_required") && err.contains("egress allow openai"),
        "{err}"
    );
    assert_eq!(project.path().read_dir()?.count(), 0);
    assert_eq!(home.path().read_dir()?.count(), 0);
    Ok(())
}

#[test]
fn invalid_limits_fail_before_consent() -> std::io::Result<()> {
    let project = tempfile::tempdir()?;
    for (option, bad) in [
        ("--max-turns", "0"),
        ("--max-turns", "-1"),
        ("--max-usd", "NaN"),
        ("--max-usd", "3.0000001"),
        ("--max-usd", "1e6"),
        ("--max-usd", "18446744073709551616"),
        ("--max-usd", "0"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_ievolve"))
            .current_dir(project.path())
            .args(["run", "--json", option, bad, "read me"])
            .output()?;
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("Invalid limit"));
    }
    Ok(())
}
