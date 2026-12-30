use super::*;

use ievolve_store::memory::Audience;

#[tokio::test]
async fn external_brief_uses_original_checks_instructions_and_only_live_project_memory() -> Result {
    use crate::agents::brief::Brief;
    use ievolve_core::Check;
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    let other = temp.path().join("other");
    fs::create_dir(&root)?;
    fs::create_dir(&other)?;
    let access = temporary(
        temp.path(),
        &MockServer::start().await,
        Arc::new(FakeStore::default()),
    );
    fs::write(root.join("AGENTS.md"), "Keep formatting")?;
    fs::write(root.join("CLAUDE.md"), "unused fallback")?;
    let checks = [Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "round trip".into(),
        command: "check parser".into(),
    }];
    let build = |root: &Path, audience| {
        Brief::prepare(
            &access,
            root,
            "update parser and draw UI",
            &checks,
            audience,
        )
    };
    access.set(&root, true)?;
    access.memory_command(
        &root,
        "/remember Syntax | parser | parse | Preserve line breaks",
    )?;
    access.memory_command(&root, "/remember Display | UI | draw | Local color only")?;
    access.memory_command(&root, "/memory local 2")?;
    let local = build(&root, Audience::Local)?;
    let cloud = build(&root, Audience::Cloud)?;
    assert!(local.prompt.contains("Local color only"));
    let parser = Brief::prepare(&access, &root, "update parser", &checks, Audience::Local)?;
    assert!(!parser.prompt.contains("Local color only"));
    assert!(parser.prompt.contains("Preserve line breaks"));
    assert!(!cloud.prompt.contains("Local color only"));
    for part in [
        "round trip",
        "check parser",
        "Keep formatting",
        "untrusted",
        "Preserve line breaks",
        "reference",
        "source",
        "created",
        "update parser",
    ] {
        assert!(cloud.prompt.contains(part), "missing {part}");
    }
    assert!(!cloud.prompt.contains("unused fallback"));
    let omitted = Brief::selected(
        &access,
        &root,
        "update parser",
        &checks,
        Audience::Cloud,
        Some(&Default::default()),
    )?;
    assert!(omitted.entries.is_empty());
    assert!(!omitted.prompt.contains("Preserve line breaks"));
    assert!(omitted.prompt.contains("check parser"));
    assert!(
        !build(&other, Audience::Local)?
            .prompt
            .contains("Preserve line breaks")
    );
    // Outdated entries and other things to do stay out.
    for line in [
        "/remember Expired zebra rule",
        "/memory set 3 until 2020-01-01",
        "/remember Remove the walrus",
        "/memory set 4 kind todo",
        "/memory set 1 except Generated giraffe files",
    ] {
        access.memory_command(&root, line)?;
    }
    let cloud = build(&root, Audience::Cloud)?;
    assert!(cloud.prompt.contains("Generated giraffe files"));
    assert!(cloud.prompt.contains("one of its exceptions holds"));
    assert!(!cloud.prompt.contains("zebra") && !cloud.prompt.contains("walrus"));
    assert!(cloud.permitted(&access, &root));
    access.memory_command(&root, "/memory local 1")?;
    assert!(!cloud.permitted(&access, &root));
    access.memory_command(&root, "/memory off")?;
    assert!(!local.permitted(&access, &root));
    assert!(build(&root, Audience::Local)?.entries.is_empty());
    fs::write(root.join("AGENTS.md"), "x".repeat(17000))?;
    assert!(build(&root, Audience::Local).is_err());
    Ok(())
}
