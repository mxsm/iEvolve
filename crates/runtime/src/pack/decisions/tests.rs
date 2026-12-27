use super::*;
use crate::{
    access::tests::{
        FakeStore,
        pins::{activate, canary},
        temporary,
    },
    pack::native::pin,
};
use ievolve_supervisor::Session;
use std::{fs, sync::Arc};
use wiremock::MockServer;

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;
const ID: &str = "external-message-compat";

#[tokio::test]
async fn inspecting_packs_in_a_new_project_does_not_initialize_it() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let owner = temporary(dir.path(), &server, Arc::new(FakeStore::default()));
    let project = dir.path().join("new");
    fs::create_dir(&project)?;
    assert!(owner.pack_status(&project)?.is_empty());
    assert!(owner.pack_decisions(&project, ID).is_err());
    assert!(owner.consent.state_root(&project, false).is_err());
    let root = owner.consent.state_root(&project, true)?;
    assert!(owner.pack_status(&project)?.is_empty());
    assert!(owner.pack_decisions(&project, ID).is_err());
    assert_eq!(fs::read_dir(root)?.count(), 0);
    Ok(())
}

fn add(owner: &CloudAccess, project: &Path, version: u32) -> Test<Version> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/packs")
        .join(ID);
    let folder = tempfile::tempdir()?;
    fs::create_dir(folder.path().join("cases"))?;
    for name in [
        "SKILL.md",
        "policy.toml",
        "checks.toml",
        "cases/internal.toml",
        "cases/public.toml",
    ] {
        let text = fs::read_to_string(source.join(name))?
            .replace("version = 1", &format!("version = {version}"));
        fs::write(folder.path().join(name), text)?;
    }
    Ok(owner.add_pack(project, folder.path())?)
}

#[tokio::test]
async fn rollback_keeps_old_task_pins_and_does_not_restore_deleted_memory() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let open = || temporary(dir.path(), &server, vault.clone());
    let owner = open();
    let project = dir.path().join("sample");
    fs::create_dir(&project)?;
    owner.memory_command(
        &project,
        "/remember Readers | messages | compatibility | Never resurrect this note.",
    )?;
    let first = add(&owner, &project, 1)?;
    activate(&owner, &project, &first)?;
    let second = add(&owner, &project, 2)?;
    canary(&owner, &project, &second)?;
    let root = owner.consent.state_root(&project, false)?;
    let mut task = Session::open(&root, &*vault, None)?;
    let old = pin(&owner, &project, &mut task)?;
    assert_eq!(old[0].pin.content_sha, second.content_sha);
    let id = task.id().to_owned();
    drop(task);
    let deletion = owner
        .memory_command(&project, "/memory delete 1")?
        .deletion
        .ok_or("deletion")?;
    owner.forget_memory(&project, &deletion, false)?;
    let record = owner.rollback_pack(&project, ID)?;
    assert_eq!(record.selected, Some(1));
    assert_eq!(record.action, "rollback");
    assert_eq!(record.actor, "user");
    assert_eq!(record.selected_effect_claim.as_deref(), Some("unproven"));
    let fresh = open();
    let mut resumed = Session::open(&root, &*vault, Some(&id))?;
    assert_eq!(
        pin(&fresh, &project, &mut resumed)?[0].pin.content_sha,
        second.content_sha
    );
    drop(resumed);
    let mut next = Session::open(&root, &*vault, None)?;
    assert_eq!(
        pin(&fresh, &project, &mut next)?[0].pin.content_sha,
        first.content_sha
    );
    drop(next);
    assert!(
        fresh
            .memory_command(&project, "/memory export")?
            .lines
            .is_empty()
    );
    let states = fresh.pack_status(&project)?;
    assert_eq!(
        states
            .iter()
            .filter(|s| s.selected)
            .map(|s| s.version.version)
            .collect::<Vec<_>>(),
        [1]
    );
    let history = fresh.pack_decisions(&project, ID)?;
    assert_eq!(history.last(), Some(&record));
    assert!(
        history
            .iter()
            .all(|d| d.effect_claim == "unproven" && d.report.is_some())
    );
    assert_eq!(fresh.rollback_pack(&project, ID)?.selected, None);
    assert!(fresh.pack_status(&project)?.iter().all(|s| !s.selected));
    assert!(fresh.rollback_pack(&project, ID).is_err());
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
async fn rejecting_a_draft_cannot_revoke_a_trial_and_disabling_cannot_enable_an_older_version()
-> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let owner = temporary(dir.path(), &server, Arc::new(FakeStore::default()));
    let project = dir.path().join("left");
    let right = dir.path().join("right");
    fs::create_dir(&project)?;
    fs::create_dir(&right)?;
    let first = add(&owner, &project, 1)?;
    canary(&owner, &project, &first)?;
    add(&owner, &project, 2)?;
    add(&owner, &right, 1)?;
    assert!(owner.reject_pack_version(&project, ID, 1, "trial").is_err());
    assert!(owner.reject_pack_version(&project, ID, 2, "   ").is_err());
    let declined = owner.reject_pack_version(&project, ID, 2, "No public change")?;
    assert_eq!(declined.reason.as_deref(), Some("No public change"));
    assert_eq!(owner.project_store(&project)?.active_packs()?[0].version, 1);
    let stopped = owner.disable_pack(&project, ID)?;
    assert!(stopped.selected.is_none());
    assert!(owner.project_store(&project)?.active_packs()?.is_empty());
    assert!(owner.rollback_pack(&project, ID).is_err());
    assert!(owner.pack_decisions(&right, ID)?.is_empty());
    assert_eq!(owner.pack_status(&right)?[0].version.state, "draft");
    Ok(())
}
