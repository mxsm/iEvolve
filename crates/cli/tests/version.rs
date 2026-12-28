use std::process::Command;

#[test]
fn prints_package_version() -> std::io::Result<()> {
    let output = Command::new(env!("CARGO_BIN_EXE_ievolve"))
        .arg("--version")
        .output()?;
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        concat!("ievolve ", env!("CARGO_PKG_VERSION"))
    );
    assert!(output.stderr.is_empty());
    Ok(())
}

#[test]
fn help_goes_to_stdout_and_mistakes_go_to_stderr() -> std::io::Result<()> {
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_ievolve"))
            .args(args)
            .output()
    };
    for args in [
        &["--help"][..],
        &["-h"],
        &["help"],
        &["exec", "--help"],
        &["help", "exec", "resume"],
        &["tui", "--help"],
        &["run", "--json", "--help"],
        &["egress", "allow", "-h"],
    ] {
        let output = run(args)?;
        assert_eq!(output.status.code(), Some(0), "{args:?}");
        assert!(output.stderr.is_empty(), "{args:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("Usage: ievolve"));
    }
    for args in [&["--nope"][..], &["egress"], &["egress", "nope"], &["run"]] {
        let output = run(args)?;
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("Usage: ievolve"));
    }
    Ok(())
}
