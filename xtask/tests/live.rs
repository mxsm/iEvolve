use std::{io, process::Command};

#[test]
fn ci_detection_precedes_option_parsing() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    for marker in ["CI", "GITHUB_ACTIONS"] {
        // An invalid budget independently prevents any real invocation.
        let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .current_dir(dir.path())
            .env_clear()
            .env(marker, "1")
            .args(["live", "--max-usd", "0"])
            .output()?;
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("disabled in CI"));
    }
    Ok(())
}
