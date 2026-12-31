use serde_json::Value;
use std::{fs, process::Command};

type Test = Result<(), Box<dyn std::error::Error>>;

#[test]
fn preflight_reports_permitted_inputs_without_running_the_supplied_command() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let project = root.join("project");
    fs::create_dir_all(project.join("node_modules"))?;
    fs::write(
        project.join("package.json"),
        r#"{"dependencies":{"private-name":"1"}}"#,
    )?;
    let output = Command::new(env!("CARGO_BIN_EXE_ievolve"))
        .env("IEVOLVE_HOME", root.join("state"))
        .current_dir(&project)
        .args([
            "preflight",
            "--json",
            "--check",
            "private-case=npm test",
            "--check",
            "other=echo private-command > marker",
        ])
        .output()?;
    assert!(output.status.success());
    let result: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(result["scope"], "permitted_project_text");
    assert_eq!(result["verified"], false);
    assert_eq!(result["readiness"], "blocked");
    assert_eq!(result["snapshot"]["files"], 1);
    assert_eq!(result["snapshot_limits"]["files"], 2048);
    assert_eq!(result["scan"]["build_entries"], 1);
    assert_eq!(result["checks"][0]["dependencies"], "node_modules_filtered");
    assert_eq!(result["checks"][1]["availability"], "unknown");
    assert!(!result.to_string().contains("private-"));
    assert!(!root.join("state").exists());
    assert_eq!(fs::read_dir(&project)?.count(), 2);
    Ok(())
}
