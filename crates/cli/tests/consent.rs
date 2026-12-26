use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
};

#[test]
fn piping_yes_cannot_silently_grant_access() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let mut child = Command::new(env!("CARGO_BIN_EXE_ievolve"))
        .current_dir(&project)
        .env("HOME", temp.path())
        .env("USERPROFILE", temp.path())
        .args(["egress", "allow", "openai"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(b"yes\n");
    }
    let output = child.wait_with_output()?;
    assert!(!output.status.success());
    let text = String::from_utf8_lossy(&output.stderr);
    for expected in [
        "api.openai.com",
        "conversation",
        "files",
        "command output",
        "AGENTS.md",
        ".gitignore",
        "keys",
        "training",
        "30 days",
        "terminal",
    ] {
        assert!(text.contains(expected), "{text}");
    }
    assert!(!temp.path().join(".ievolve").exists());
    Ok(())
}

#[test]
fn malformed_import_reveals_neither_the_path_nor_its_contents() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("sensitive-file");
    fs::write(&path, "fake-token\nsecond-line")?;
    let output = Command::new(env!("CARGO_BIN_EXE_ievolve"))
        .current_dir(temp.path())
        .args(["auth", "openai", "--from-file"])
        .arg(&path)
        .output()?;
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(error.contains("single API key"));
    assert!(!error.contains("fake-token"));
    assert!(!error.contains("sensitive-file"));
    assert!(output.stdout.is_empty());
    assert!(path.is_file());
    Ok(())
}
