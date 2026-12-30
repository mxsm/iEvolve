use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
};

#[cfg(feature = "learning")]
#[test]
fn piping_yes_cannot_start_or_resume_an_evaluation() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    for args in [&["run", "cart"][..], &["run", "cart", "--resume", "1"]] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ievolve"))
            .current_dir(&project)
            .env("HOME", temp.path())
            .env("USERPROFILE", temp.path())
            .arg("eval")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(mut input) = child.stdin.take() {
            let _ = input.write_all(b"yes\n");
        }
        let output = child.wait_with_output()?;
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("terminal"));
        assert!(!temp.path().join(".ievolve").exists());
    }
    Ok(())
}

#[test]
fn only_interactive_users_can_raise_a_level() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let work = temp.path().join("repo");
    fs::create_dir(&work)?;
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_ievolve"))
            .current_dir(&work)
            .env("HOME", temp.path())
            .env("USERPROFILE", temp.path())
            .arg("egress")
            .args(args)
            .output()
    };
    for args in [&["selected", "registry.npmjs.org"][..], &["unrestricted"]] {
        let result = invoke(args)?;
        let reason = String::from_utf8(result.stderr)?;
        assert!(
            !result.status.success() && reason.contains("terminal") && reason.contains("path"),
            "{reason}"
        );
    }
    for bad in ["localhost", "127.0.0.1", "*", "api.openai.com:443", "a/b"] {
        assert!(!invoke(&["selected", bad])?.status.success());
    }
    for args in [&["allow", "deepseek"][..], &["selected", "deepseek"]] {
        let output = invoke(args)?;
        let reason = String::from_utf8(output.stderr)?;
        assert!(!output.status.success());
        assert!(
            reason.contains("api.deepseek.com") && reason.contains("terminal"),
            "{reason}"
        );
    }
    assert!(
        !invoke(&["selected", "deepseek", "search"])?
            .status
            .success()
    );
    assert!(invoke(&["status"])?.status.success());
    assert!(invoke(&["log"])?.stdout.is_empty());
    assert!(!temp.path().join(".ievolve").exists());
    Ok(())
}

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

#[test]
fn only_interactive_users_can_add_sandbox_folders() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let work = temp.path().join("repo");
    fs::create_dir(&work)?;
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_ievolve"))
            .current_dir(&work)
            .env("HOME", temp.path())
            .env("USERPROFILE", temp.path())
            .args(["sandbox", "tools"])
            .args(args)
            .output()
    };
    let refused = invoke(&["set", "/opt/rust"])?;
    let reason = String::from_utf8(refused.stderr)?;
    assert!(!refused.status.success() && reason.contains("terminal"));
    assert!(reason.contains("/opt/rust") && reason.contains("read-only"));
    assert!(!invoke(&["set"])?.status.success());
    let status = invoke(&["status"])?;
    assert!(status.status.success());
    assert_eq!(String::from_utf8(status.stdout)?.trim(), "[]");
    assert!(!temp.path().join(".ievolve").exists());
    Ok(())
}

#[test]
fn a_key_never_appears_in_a_message() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    // The provider would reject this key, but these commands stop before asking it.
    let key = format!("sk-{}", "example0".repeat(4));
    let run = |args: &[&str], input: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ievolve"))
            .current_dir(temp.path())
            .env("IEVOLVE_HOME", temp.path().join("home"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input);
        }
        child.wait_with_output()
    };
    let spaced = format!("{key} {key}");
    let assigned = format!("--with-api-key={key}");
    for (args, input, code, message) in [
        (&["login", key.as_str()][..], "", 2, "Do not write the key"),
        (&["login", &assigned], "", 2, "--with-api-key"),
        (&["auth", "openai", &key], "", 2, "Do not write the key"),
        (&["logout", &key], "", 2, "unexpected"),
        (&["login"], key.as_str(), 2, "--with-api-key"),
        (
            &["login", "--with-api-key"],
            &spaced,
            1,
            "without whitespace",
        ),
        (&["login", "--with-api-key"], "", 1, "without whitespace"),
        (&["login", "--from-file", "missing"], "", 1, "key file"),
    ] {
        let output = run(args, input.as_bytes())?;
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(code), "{error}");
        assert!(
            output.stdout.is_empty() && error.contains(message),
            "{error}"
        );
        assert!(!error.contains("example0"), "{message}");
    }
    assert_eq!(temp.path().read_dir()?.count(), 0);
    Ok(())
}

#[test]
fn doctor_names_each_problem_and_writes_no_file() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let output = Command::new(env!("CARGO_BIN_EXE_ievolve"))
        .current_dir(&project)
        .env("IEVOLVE_HOME", temp.path().join("home"))
        .arg("doctor")
        .output()?;
    // This project has no permission yet, so there is always a problem.
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8_lossy(&output.stdout);
    for name in ["Terminal", "OpenAI key", "Project access", "Sandbox"] {
        assert!(text.contains(name), "{text}");
    }
    assert!(text.contains("ievolve egress allow openai"), "{text}");
    assert!(!temp.path().join("home").exists());
    assert_eq!(project.read_dir()?.count(), 0);
    Ok(())
}
