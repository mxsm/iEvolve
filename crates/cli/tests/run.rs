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
        &["run", "--json", "--sandbox", "Print the working directory"],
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
        assert!(
            !output.status.success() && output.stdout.is_empty(),
            "{args:?}"
        );
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(message), "{args:?} {error}");
        Ok(())
    };
    for invalid in [
        "../session",
        r"..\session",
        "",
        "abcd",
        "0123456789abcdef0123456789abcdeZ",
        "0123456789abcdef0123456789abcdeF",
    ] {
        rejected(&["watch", "--json", invalid], "Invalid session ID")?;
        rejected(
            &["resume", "--json", invalid, "follow up"],
            "Invalid session ID",
        )?;
    }
    for args in [
        &["resume", "--json", SESSION][..],
        &["resume", "--json", SESSION, "one", "two"],
        &["watch", "--json"],
        &["watch", "--json", SESSION, "follow up"],
        &["watch", SESSION],
        &["run", "--json", "--check", "Tests", "goal"],
        &["run", "--json", "--check", "=command", "goal"],
        &["run", "--json", "--check", "Tests= ", "goal"],
        &["run", "--json", "--check", "--mode", "goal"],
        &["run", "--json", "--remove-check", "", "goal"],
        &[
            "resume",
            "--json",
            SESSION,
            "--remove-check",
            "--plan",
            "goal",
        ],
        &[
            "run",
            "--json",
            "--max-seconds",
            "1",
            "--max-seconds",
            "2",
            "goal",
        ],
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
    ] {
        rejected(args, "Usage:")?;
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
        "Usage:",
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
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("Invalid limit"));
    }
    Ok(())
}
