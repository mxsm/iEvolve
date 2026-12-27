use super::*;
mod details;
#[cfg(feature = "learning")]
mod proposals;
mod recall;
use ievolve_store::memory::Audience;

#[tokio::test]
async fn project_commands_require_explicit_sharing_and_a_fresh_deletion_plan() -> Result {
    let temp = tempfile::tempdir()?;
    let a = temp.path().join("project");
    let b = temp.path().join("other");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault.clone());
    let command = |s: &str| access.memory_command(&a, s);
    command("/remember Protocol | reader | readV1,decode | Keep old readers working")?;
    command("/remember Protocol | test | secret | local note")?;
    command("/memory local 2")?;
    assert!(
        access
            .memory_command(&b, "/memory export")?
            .lines
            .is_empty()
    );
    assert_eq!(vault.reads.load(Ordering::SeqCst), 0);
    assert!(crate::OPENAI_NOTICE.to_lowercase().contains("memory"));
    access.set(&a, true)?;
    assert_eq!(access.older_memories(&a)?, 1);
    command(&format!(
        "/remember Cart | total | totalCents | compute {FAKE}"
    ))?;
    let cloud = |id| -> Result<bool> {
        Ok(access
            .project_store(&a)?
            .read_memory(id, Audience::Cloud)?
            .is_some())
    };
    assert!(cloud(3)? && !cloud(1)? && !cloud(2)?);
    access.decide_older(&a, true)?;
    assert_eq!(access.older_memories(&a)?, 0);
    assert!(cloud(1)? && !cloud(2)?);
    command("/memory pin 1")?;
    let listing = command("/memory")?.lines.join("\n");
    assert!(listing.contains("Keep old readers working") && listing.contains("pinned"));
    assert!(!listing.contains(FAKE));
    command("/memory correct 1 Keep old readers and writers working")?;
    assert!(!cloud(1)? && cloud(4)?);
    assert!(command("/memory show 4")?.lines.join("").contains("readV1"));
    assert!(
        command("/memory export")?
            .lines
            .iter()
            .all(|s| serde_json::from_str::<serde_json::Value>(s).is_ok())
    );
    command("/memory off")?;
    assert!(!cloud(4)?);
    command("/memory on")?;
    assert!(cloud(4)?);
    access.set(&a, false)?;
    assert!(!cloud(4)?);
    let view = command("/memory delete 1")?;
    let shown = view.lines.join("\n");
    assert!(
        shown.contains("Entry #1 \"Keep old readers working\""),
        "{shown}"
    );
    assert!(shown.contains("Entry #4 \"Keep old readers and writers working\""));
    assert!(!shown.contains("local note"));
    let plan = view.deletion.ok_or("preview")?;
    assert_eq!(plan.entries, [1, 4]);
    assert_eq!(command("/memory export")?.lines.len(), 4);
    let fresh = temporary(temp.path(), &server, vault.clone());
    let report = fresh.forget_memory(&a, &plan, false)?.lines.join("");
    assert!(report.contains("providers") && report.contains("4"));
    assert_eq!(command("/memory export")?.lines.len(), 2);
    assert!(command("/memory delete -1").is_err());
    assert!(command("/memory confirm-delete 2").is_err());
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn unrelated_sentences_both_apply_and_a_conflict_explains_the_choice() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    let command = |s: &str| {
        Ok::<_, ievolve_core::RunError>(access.memory_command(&project, s)?.lines.join("\n"))
    };
    let applies = |id| -> Result<bool> {
        Ok(access
            .project_store(&project)?
            .read_memory(id, Audience::Local)?
            .is_some())
    };
    command("/remember Use pnpm for installs")?;
    command("/remember Use integer cents for money")?;
    assert!(applies(1)? && applies(2)?);
    let shown = command("/remember Use npm for installs")?;
    assert!(
        shown.contains("Still applies: #1 \"Use pnpm for installs\""),
        "{shown}"
    );
    for choice in ["confirm 3", "confirm 1", "keep 3"] {
        assert!(shown.contains(&format!("/memory {choice}")), "{shown}");
    }
    assert!(applies(1)? && !applies(3)?);
    command("/memory confirm 3")?;
    assert!(!applies(1)? && applies(2)? && applies(3)?);
    Ok(())
}

#[tokio::test]
async fn declining_older_memory_sticks_across_subsequent_grants() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    access.memory_command(&project, "/remember Only use integer cents")?;
    access.set(&project, true)?;
    assert_eq!(access.older_memories(&project)?, 1);
    access.decide_older(&project, false)?;
    access.set(&project, false)?;
    access.set(&project, true)?;
    assert_eq!(access.older_memories(&project)?, 0);
    assert!(
        access
            .project_store(&project)?
            .read_memory(1, Audience::Cloud)?
            .is_none()
    );
    let shown = access.memory_command(&project, "/memory show 1")?;
    assert!(shown.lines[0].contains("#1") && shown.lines[0].contains("local"));
    Ok(())
}
