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
fn a_folder_cannot_supply_an_approval_decision() -> std::io::Result<()> {
    let home = tempfile::tempdir()?;
    for args in [
        &["add", ".", "--approve"][..],
        &["add", "."],
        &["show", "cart", "0"],
        &["approve", "cart"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_ievolve"))
            .current_dir(home.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .arg("pack")
            .args(args)
            .output()?;
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
    assert_eq!(home.path().read_dir()?.count(), 0);
    Ok(())
}
