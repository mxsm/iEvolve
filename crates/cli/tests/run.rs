use std::process::Command;

const SESSION: &str = "0123456789abcdef0123456789abcdef";

#[test]
fn nested_invocations_require_the_approved_root_and_cannot_select_an_unrelated_tree()
-> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let work = temp.path().join("project/child");
    let other = temp.path().join("other");
    std::fs::create_dir_all(&work)?;
    std::fs::create_dir_all(&other)?;
    for (root, reason) in [
        ("..", "project_consent_required"),
        ("../../other", "invalid_project_folder"),
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_ievolve"))
            .current_dir(&work)
            .env("USERPROFILE", temp.path())
            .env("HOME", temp.path())
            .args(["--project", root, "run", "--json", "ask"])
            .output()?;
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains(reason));
        assert!(result.stdout.is_empty());
    }
    Ok(())
}

#[test]
fn no_arguments_require_an_interactive_terminal_without_creating_a_session() -> std::io::Result<()>
{
    let home = tempfile::tempdir()?;
    let result = Command::new(env!("CARGO_BIN_EXE_ievolve"))
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .output()?;
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("interactive terminal"));
    assert_eq!(home.path().read_dir()?.count(), 0);
    Ok(())
}

#[test]
fn missing_consent_stops_run_without_output_or_project_changes() -> std::io::Result<()> {
    let home = tempfile::tempdir()?;
    let project = tempfile::tempdir()?;
    for args in [
        &["run", "--json", "What does the parser do?"][..],
        &[
            "run",
            "--json",
            "--local-commands",
            "Print the working directory",
        ],
        &["run", "--json", "--mode", "ask", "--plan", "Prepare a plan"],
        &[
            "run",
            "--json",
            "--mode",
            "ask",
            "--max-seconds",
            "90",
            "--max-tokens",
            "9000",
            "--check",
            "Tests=MODE=debug ./test",
            "--check",
            "Build=./build",
            "Fix the bug",
        ],
        &[
            "resume",
            "--json",
            SESSION,
            "--approve-plan",
            "--remove-check",
            "Style",
            "--remove-check",
            "Build",
            "Follow the plan",
        ],
        &[
            "resume",
            "--json",
            SESSION,
            "--max-usd",
            "0.50",
            "--max-turns",
            "3",
            "What about errors?",
        ],
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_ievolve"))
            .current_dir(project.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .args(args)
            .output()?;
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        let err = String::from_utf8_lossy(&result.stderr);
        assert!(
            err.contains("project_consent_required") && err.contains("egress allow openai"),
            "{err}"
        );
        // Earlier forms name the current one, and never on standard output.
        assert_eq!(err.matches("Note: ").count(), 1, "{err}");
        assert!(err.starts_with("Note: ") && err.contains("`ievolve exec"));
        assert_eq!(project.path().read_dir()?.count(), 0);
        assert_eq!(home.path().read_dir()?.count(), 0);
    }
    Ok(())
}

#[test]
fn session_commands_reject_traversal_bad_ids_and_invalid_arguments() -> std::io::Result<()> {
    let home = tempfile::tempdir()?;
    let project = tempfile::tempdir()?;
    let rejected = |args: &[&str], message: &str| -> std::io::Result<()> {
        let output = Command::new(env!("CARGO_BIN_EXE_ievolve"))
            .current_dir(project.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .args(args)
            .output()?;
        assert!(output.stdout.is_empty(), "{args:?}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(message), "{args:?} {error}");
        // Only an argument mistake exits with 2. A note about an earlier form
        // can come before it.
        let mistake = error.lines().any(|line| line.starts_with("error: "));
        let expected = if mistake { 2 } else { 1 };
        assert_eq!(output.status.code(), Some(expected), "{args:?} {error}");
        Ok(())
    };
    for invalid in [
        "../session",
        r"..\session",
        "",
        "abc",
        "0123456789abcdef0123456789abcdef0",
        "0123456789abcdef0123456789abcdeZ",
        "0123456789abcdef0123456789abcdeF",
    ] {
        rejected(&["watch", "--json", invalid], "Invalid session ID")?;
        rejected(
            &["resume", "--json", invalid, "follow up"],
            "Invalid session ID",
        )?;
    }
    for (args, named) in [
        (&["resume", "--json", SESSION][..], "prompt is empty"),
        (&["resume", "--json", SESSION, "one", "two"], "'two'"),
        (&["watch", "--json"], "<SESSION>"),
        (&["watch", "--json", SESSION, "follow up"], "'follow up'"),
        (&["watch", SESSION], "--json"),
        (&["run", "--json", "--check", "Tests", "goal"], "--check"),
        (&["run", "--json", "--check", "=command", "goal"], "--check"),
        (&["run", "--json", "--check", "Tests= ", "goal"], "--check"),
        (&["run", "--json", "--check", "--mode", "goal"], "--check"),
        (
            &["run", "--json", "--remove-check", "", "goal"],
            "--remove-check",
        ),
        (
            &[
                "resume",
                "--json",
                SESSION,
                "--remove-check",
                "--plan",
                "goal",
            ],
            "--remove-check",
        ),
        (
            &[
                "run",
                "--json",
                "--max-seconds",
                "1",
                "--max-seconds",
                "2",
                "goal",
            ],
            "--max-seconds",
        ),
        (
            &[
                "resume",
                "--json",
                SESSION,
                "--max-tokens",
                "1",
                "--max-tokens",
                "2",
                "goal",
            ],
            "--max-tokens",
        ),
        (&["reviw"], "'review'"),
        (&["exec", "--json", "/review"], "ievolve review"),
        (&["-C", "missing", "egress", "status"], "--cd"),
        (&["--project", "missing", "egress", "status"], "--project"),
    ] {
        rejected(args, named)?;
        rejected(args, "error: ")?;
    }
    rejected(
        &["resume", "--json", SESSION, "--max-usd", "0", "question"],
        "Invalid limit",
    )?;
    for prefix in [
        &["run", "--json"][..],
        &["resume", "--json", SESSION],
        &["tui"],
    ] {
        for (model, level, code) in [
            ("unknown", "medium", "unsupported_model"),
            ("qwen3:1.7b", "medium", "unsupported_effort"),
            ("gpt-6.2-sol", "none", "unsupported_effort"),
        ] {
            let mut args = prefix.to_vec();
            args.extend(["--model", model, "--effort", level]);
            if prefix[0] != "tui" {
                args.push("goal");
            }
            rejected(&args, code)?;
        }
    }
    // A valid local lookup neither prompts for egress nor creates a session.
    rejected(&["watch", "--json", SESSION], "session_missing")?;
    rejected(&["undo", SESSION, "1"], "session_missing")?;
    rejected(&["undo", SESSION, "0"], "Invalid message")?;
    rejected(&["undo", "../../other", "1"], "Invalid session ID")?;
    #[cfg(not(feature = "live"))]
    rejected(
        &["resume", "--json", SESSION, "--record", "out", "question"],
        "--record",
    )?;
    #[cfg(feature = "live")]
    {
        let output = home.path().join("record.json");
        let path = output.to_str().ok_or(std::io::ErrorKind::InvalidInput)?;
        rejected(
            &["resume", "--json", SESSION, "--record", path, "question"],
            "project_consent_required",
        )?;
    }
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
        ("--max-seconds", "0"),
        ("--max-seconds", "-1"),
        ("--max-seconds", "1.5"),
        ("--max-seconds", "18446744073709551616"),
        ("--max-tokens", "0"),
        ("--max-tokens", "-1"),
        ("--max-tokens", "1e4"),
        ("--max-tokens", "18446744073709551616"),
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
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("Invalid limit") && error.contains(option));
    }
    Ok(())
}

#[test]
fn a_directory_option_selects_the_project_before_anything_starts() -> std::io::Result<()> {
    let home = tempfile::tempdir()?;
    let project = home.path().join("project");
    std::fs::create_dir_all(project.join("child"))?;
    for (args, code, message) in [
        (&["-C", "project", "egress", "status"][..], 0, ""),
        (&["egress", "status", "--cd", "project/child"], 0, ""),
        (
            &["-C", "project/child", "--project", "..", "egress", "status"],
            0,
            "",
        ),
        (
            &[
                "-C",
                "project/child",
                "--project",
                "../..",
                "exec",
                "--json",
                "hi",
            ],
            1,
            "project_consent_required",
        ),
        (
            &["-C", "project", "--project", "child", "egress", "status"],
            2,
            "invalid_project_folder",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_ievolve"))
            .current_dir(home.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .args(args)
            .output()?;
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(code), "{args:?} {error}");
        assert!(error.contains(message), "{args:?} {error}");
        assert_eq!(output.stdout.is_empty(), code != 0, "{args:?}");
    }
    Ok(())
}

#[test]
fn usage_errors_escape_control_characters() -> std::io::Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_ievolve"))
        .args(["exec", "--json", "goal", "\x1b[2Jextra"])
        .output()?;
    assert_eq!(output.status.code(), Some(2));
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("[2Jextra") && !error.contains('\x1b'),
        "{error}"
    );
    Ok(())
}

/// Run with piped input in an empty project and return the exit code, stdout and stderr.
fn piped(args: &[&str], input: &[u8]) -> std::io::Result<(Option<i32>, String, String)> {
    use std::{io::Write, process::Stdio};
    let home = tempfile::tempdir()?;
    let project = tempfile::tempdir()?;
    let mut child = Command::new(env!("CARGO_BIN_EXE_ievolve"))
        .current_dir(project.path())
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut pipe) = child.stdin.take() {
        // The command may stop reading before the end.
        let _ = pipe.write_all(input);
    }
    let output = child.wait_with_output()?;
    assert_eq!(project.path().read_dir()?.count(), 0);
    let text = |bytes| String::from_utf8_lossy(bytes).into_owned();
    Ok((
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr),
    ))
}

#[test]
fn a_project_without_sessions_says_so() -> std::io::Result<()> {
    let (code, stdout, stderr) = piped(&["resume"], b"")?;
    assert_eq!(code, Some(2));
    assert_eq!(stdout, "There is no session in this project yet.\n");
    assert!(stderr.contains("--last"));
    for (args, expected, message) in [
        (&["-c"][..], 1, "no session in this project"),
        (
            &["exec", "resume", "--last", "hi"],
            1,
            "no session in this project",
        ),
        (&["resume", "abcd"], 2, "starts with \"abcd\""),
        (&["watch", "--json", "abcd"], 2, "starts with \"abcd\""),
        (
            &["events", "--json", "abcd", "--after", "0"],
            2,
            "starts with \"abcd\"",
        ),
        (&["undo", "abcd", "1"], 2, "starts with \"abcd\""),
        (&["fork", "abcd"], 2, "starts with \"abcd\""),
        (&["fork", SESSION], 1, "no such session"),
    ] {
        let (code, stdout, stderr) = piped(args, b"")?;
        assert_eq!(code, Some(expected), "{args:?} {stderr}");
        assert!(stdout.is_empty() && stderr.contains(message), "{stderr}");
    }
    Ok(())
}

#[test]
fn piped_input_can_supply_the_prompt() -> std::io::Result<()> {
    // Reaching the consent check means that the arguments and the input were accepted.
    for args in [
        &["exec"][..],
        &["exec", "-"],
        &["-p"],
        &["exec", "Sum it up"],
    ] {
        let (code, stdout, stderr) = piped(args, b"some text\n")?;
        assert_eq!(code, Some(1), "{args:?} {stderr}");
        assert!(stdout.is_empty() && stderr.contains("project_consent_required"));
    }
    for (args, input, message) in [
        (&["exec"][..], &b""[..], "prompt is empty"),
        (&["exec"], b"/review", "ievolve review"),
        (&["exec", "Sum it up"], b"\xff\xfe", "UTF-8"),
        (&["exec", "-o", "missing/out.txt", "hi"], b"", "--output"),
    ] {
        let (code, stdout, stderr) = piped(args, input)?;
        assert_eq!(code, Some(2), "{args:?} {stderr}");
        assert!(stdout.is_empty() && stderr.contains(message), "{stderr}");
    }
    let (code, _, stderr) = piped(&["exec", "hi"], &vec![b'a'; 10 * 1024 * 1024 + 1])?;
    assert_eq!(code, Some(2));
    assert!(stderr.contains("10 MB"));
    // The earlier form leaves standard input alone.
    let (code, _, stderr) = piped(&["run", "--json", "hi"], b"\xff")?;
    assert_eq!(code, Some(1), "{stderr}");
    Ok(())
}

#[test]
fn a_result_object_reports_a_task_that_could_not_start() -> std::io::Result<()> {
    let (code, stdout, stderr) = piped(&["-p", "hi", "--output-format", "json"], b"")?;
    assert_eq!(code, Some(1));
    let result: serde_json::Value = serde_json::from_str(&stdout)?;
    assert_eq!(result["status"], "failed");
    assert_eq!(result["error"], "project_consent_required");
    assert!(result["answer"].is_null() && stderr.contains("egress allow openai"));
    Ok(())
}
