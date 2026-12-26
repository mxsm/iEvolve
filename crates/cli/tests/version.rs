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
