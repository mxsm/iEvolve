use std::process::Command;

#[test]
fn pack_check_is_an_explicit_build_option() -> std::io::Result<()> {
    let home = tempfile::tempdir()?;
    let output = Command::new(env!("CARGO_BIN_EXE_ievolve"))
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .args(["pack", "check"])
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/packs/external-message-compat"
        ))
        .output()?;
    assert_eq!(output.status.success(), cfg!(feature = "learning"));
    if cfg!(feature = "learning") {
        assert!(String::from_utf8_lossy(&output.stdout).contains("external-message-compat v1"));
        assert!(String::from_utf8_lossy(&output.stdout).contains("Benefit unproven."));
        assert!(!String::from_utf8_lossy(&output.stdout).contains("python"));
    } else {
        assert!(output.stdout.is_empty());
    }
    assert_eq!(home.path().read_dir()?.count(), 0);
    Ok(())
}

#[test]
fn invalid_folders_and_malformed_decisions_never_write_project_data() -> std::io::Result<()> {
    let home = tempfile::tempdir()?;
    for args in [
        &["add", ".", "--approve"][..],
        &["add", "."],
        &["show", "cart", "0"],
        &["approve", "cart", "--yes"],
        &["confirm", "cart", "1", "--yes"],
        &["reject", "cart", "2"],
        &["reject", "cart", "0", "wrong paths"],
        &["reject", "cart", "1", " "],
        &["disable", "--all"],
        &["rollback", "cart", "1"],
        &["history"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_ievolve"))
            .current_dir(home.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .arg("pack")
            .args(args)
            .output()?;
        assert!(!output.status.success(), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
    }
    assert_eq!(home.path().read_dir()?.count(), 0);
    Ok(())
}

#[test]
fn pack_help_lists_decision_commands_only_with_learning() -> std::io::Result<()> {
    let home = tempfile::tempdir()?;
    let output = Command::new(env!("CARGO_BIN_EXE_ievolve"))
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .args(["pack", "--help"])
        .output()?;
    assert_eq!(output.status.success(), cfg!(feature = "learning"));
    let help = String::from_utf8_lossy(&output.stdout);
    for command in [
        "pack reject <id> <version> <reason>",
        "pack disable <id>",
        "pack rollback <id>",
        "pack history <id>",
    ] {
        assert_eq!(
            help.contains(command),
            cfg!(feature = "learning"),
            "{command}"
        );
    }
    assert_eq!(home.path().read_dir()?.count(), 0);
    Ok(())
}

#[test]
fn piped_answers_never_open_the_project_or_authorize_a_pack() -> std::io::Result<()> {
    use std::{io::Write, process::Stdio};
    let home = tempfile::tempdir()?;
    for action in ["approve", "confirm"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ievolve"))
            .current_dir(home.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .args(["pack", action, "cart", "1"])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        if let Some(mut input) = child.stdin.take() {
            // The CLI can reject the redirection before we finish writing.
            let _ = input.write_all(b"yes\nyes\nyes\n");
        }
        let result = child.wait_with_output()?;
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        let message = String::from_utf8_lossy(&result.stderr);
        assert_eq!(
            message.contains("interactive terminal"),
            cfg!(feature = "learning")
        );
        assert_eq!(home.path().read_dir()?.count(), 0);
    }
    Ok(())
}
