use std::{fs, io, path::Path, process::Command};

fn package(root: &Path, name: &str, deps: &str) -> io::Result<()> {
    let dir = root.join(name);
    fs::create_dir_all(dir.join("src"))?;
    fs::write(dir.join("src/lib.rs"), "")?;
    fs::write(
        dir.join("Cargo.toml"),
        format!(
            r#"[package]
name = "ievolve-{name}"
version = "0.1.0"
edition = "2024"
{deps}
"#
        ),
    )
}

#[test]
fn checks_declared_edges_even_when_renamed_or_inactive() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    fs::write(
        root.path().join("Cargo.toml"),
        r#"[workspace]
members = ["core", "kernel", "store", "app", "runtime", "cli", "tui"]
resolver = "3"
"#,
    )?;
    let core = "[dependencies]\nievolve-core = { path = '../core' }";
    package(root.path(), "core", "")?;
    package(root.path(), "store", core)?;
    package(root.path(), "kernel", core)?;
    package(
        root.path(),
        "runtime",
        "[dependencies]\nievolve-store = { path = '../store' }",
    )?;
    let runtime = "[dependencies]\nievolve-runtime = { path = '../runtime' }";
    package(root.path(), "app", runtime)?;
    package(root.path(), "tui", runtime)?;
    package(
        root.path(),
        "cli",
        &format!("{runtime}\nievolve-tui = {{ path = '../tui' }}"),
    )?;

    let check = || {
        Command::new(env!("CARGO_BIN_EXE_xtask"))
            .current_dir(root.path())
            .arg("check-deps")
            .output()
    };
    let valid = check()?;
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );

    package(
        root.path(),
        "kernel",
        "[dependencies]\nievolve-store = { path = '../store' }",
    )?;
    package(
        root.path(),
        "app",
        r#"[target.'cfg(target_os = "none")'.build-dependencies]
db = { package = "ievolve-store", path = "../store", optional = true }"#,
    )?;
    let invalid = check()?;
    assert!(!invalid.status.success());
    let errors = String::from_utf8_lossy(&invalid.stderr);
    assert!(
        errors.contains("ievolve-kernel -> ievolve-store"),
        "{errors}"
    );
    assert!(errors.contains("ievolve-app -> ievolve-store"), "{errors}");
    Ok(())
}
