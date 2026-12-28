use std::process::Command;

#[test]
fn background_permissions_and_clear_need_an_interactive_user() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    std::fs::create_dir(&project)?;
    for action in ["on", "allow-cloud", "clear"] {
        let result = Command::new(env!("CARGO_BIN_EXE_ievolve"))
            .current_dir(&project)
            .env("HOME", temp.path())
            .env("USERPROFILE", temp.path())
            .args(["queue", action])
            .output()?;
        assert!(!result.status.success());
        let error = String::from_utf8_lossy(&result.stderr);
        if cfg!(feature = "learning") {
            assert!(error.contains("interactive terminal"));
        } else {
            assert!(error.contains("not part of this build"));
        }
        assert!(!temp.path().join(".ievolve").exists());
    }
    Ok(())
}
