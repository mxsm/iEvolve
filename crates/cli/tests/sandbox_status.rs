use serde_json::Value;
use std::{fs, path::Path, process::Command};

type Test = Result<(), Box<dyn std::error::Error>>;

fn status(temp: &Path) -> Command {
    let mut process = Command::new(env!("CARGO_BIN_EXE_ievolve"));
    process
        .env("IEVOLVE_HOME", temp.join("state"))
        .current_dir(temp.join("project"))
        .args(["sandbox", "status", "--json"]);
    process
}

#[cfg(windows)]
#[test]
fn missing_native_prerequisites_leave_the_probes_unknown() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("project"))?;
    let output = status(root)
        .env("LOCALAPPDATA", root.join("missing"))
        .output()?;
    assert!(output.status.success());
    let result: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(result["backend"], "windows-mxc");
    assert_eq!(result["ready"], false);
    assert_eq!(result["host_fallback"], false);
    assert_eq!(result["tools"]["state"], "unchecked");
    assert_eq!(result["probes"], Value::Null);
    assert!(!root.join("state").exists());
    assert!(!root.join("missing").exists());
    assert_eq!(fs::read_dir(root.join("project"))?.count(), 0);
    Ok(())
}

#[test]
#[ignore = "requires a working native command sandbox"]
fn live_status_reports_only_the_effective_boundary() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("project"))?;
    fs::write(root.join("project/private"), "synthetic-private-value")?;
    let output = status(root).output()?;
    assert!(output.status.success());
    let result: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(result["mode"], "required");
    assert_eq!(result["ready"], true, "{result}");
    assert_eq!(result["linux_bridge"], cfg!(target_os = "linux"));
    assert_eq!(result["probes"]["network_blocked"], true);
    assert_eq!(result["tools"]["active"], 0);
    assert!(!result.to_string().contains("synthetic-private-value"));
    assert!(!root.join("state").exists());
    assert_eq!(fs::read_dir(root.join("project"))?.count(), 1);

    #[cfg(windows)]
    {
        fs::create_dir(root.join("state"))?;
        fs::write(
            root.join("state/sandbox-tools.windows.json"),
            br#"["C:\\synthetic-tool-path"]"#,
        )?;
        let output = status(root).output()?;
        assert!(output.status.success());
        let stale: Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(stale["ready"], false);
        assert_eq!(stale["reason"], "sandbox_tools_changed");
        assert_eq!(stale["probes"]["network_blocked"], true);
        assert!(!stale.to_string().contains("synthetic-tool-path"));
    }
    Ok(())
}
