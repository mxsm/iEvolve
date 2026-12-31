use super::*;
use crate::desktop::test_client as client;
use crate::{SessionOptions, User};
use ievolve_core::AgentEvent;
use ievolve_supervisor::Session;
use std::{fs, process::Command, time::Duration};

type Test = Result<(), Box<dyn std::error::Error>>;

#[test]
fn a_claimed_session_only_waits_while_the_controller_is_answering() -> Test {
    struct Dialog<'a>(&'a CloudAccess);
    impl User for Dialog<'_> {
        fn answer(&self, _: &AgentEvent) -> Result<Option<String>, RunError> {
            assert_eq!(
                self.0.project_catalog()?.projects()[0].sessions[0].activity,
                Activity::Waiting
            );
            Ok(None)
        }
    }
    let temp = tempfile::tempdir()?;
    let repo = temp.path().join("shop");
    fs::create_dir(&repo)?;
    let access = client(temp.path());
    access.remember_project(&repo)?;
    let root = access.consent.state_root(&repo, true)?;
    let id = Session::open(&root, &*access.credentials, None)?
        .id()
        .to_owned();
    let (owner, _) = access.claim(&repo, Some(&id))?;
    let mut writer = Session::open(&root, &*access.credentials, Some(&id))?;
    let dialog = Dialog(&owner);
    let options = SessionOptions {
        id: Some(&id),
        limits: crate::DEFAULT_LIMITS,
        record: None,
        mode: crate::PermissionMode::ReadOnly,
        writes: crate::Writes::Disabled,
        checks: vec![],
        remove_checks: vec![],
        plan: false,
        approve_plan: false,
        user: Some(&dialog),
    };
    let user = owner
        .prompt_user(&repo, &options)
        .ok_or("missing live user")?;
    let request = AgentEvent::Question {
        question: "What next?".into(),
        options: vec![],
    };
    writer.record_event(&request)?;
    assert_eq!(
        owner.project_catalog()?.projects()[0].sessions[0].activity,
        Activity::Running
    );
    assert_eq!(user.answer(&request)?, None);
    assert_eq!(
        owner.project_catalog()?.projects()[0].sessions[0].activity,
        Activity::Running
    );
    assert_eq!(
        access.project_catalog()?.projects()[0].sessions[0].activity,
        Activity::Terminal
    );
    drop(writer);
    assert_eq!(
        owner.project_catalog()?.projects()[0].sessions[0].activity,
        Activity::Stopped
    );
    Ok(())
}

async fn change(catalog: &mut Catalog) -> Test {
    tokio::time::timeout(Duration::from_secs(5), catalog.changed()).await??;
    Ok(())
}

#[tokio::test]
async fn a_second_process_can_observe_without_claiming_or_decrypting() -> Test {
    const CHILD: &str = "IEVOLVE_TEST_CATALOG_OBSERVER";
    if let Some(base) = std::env::var_os(CHILD) {
        let base = Path::new(&base);
        let reader = client(base);
        // This process has an empty credential store.
        let catalog = reader.project_catalog()?;
        assert_eq!(catalog.projects().len(), 1);
        let project = &catalog.projects()[0];
        assert_eq!(project.name, "shop");
        assert_eq!(project.sessions.len(), 1);
        assert_eq!(project.sessions[0].activity, Activity::Terminal);
        assert!(!format!("{project:?}").contains("private prompt"));
        reader.remember_project(&base.join("two/shop"))?;
        return Ok(());
    }
    let temp = tempfile::tempdir()?;
    let base = temp.path();
    let first = base.join("one/shop");
    let second = base.join("two/shop");
    fs::create_dir_all(&first)?;
    fs::create_dir_all(&second)?;
    let access = client(base);
    let project = access.remember_project(&first)?;
    let root = access.consent.state_root(&first, true)?;
    let mut writer = Session::open(&root, &*access.credentials, None)?;
    let id = writer.id().to_owned();
    writer.record_event(&AgentEvent::Text("private prompt".into()))?;
    let mut catalog = access.project_catalog()?;
    let output = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "desktop::catalog::tests::a_second_process_can_observe_without_claiming_or_decrypting",
        ])
        .env(CHILD, base)
        .output()?;
    assert!(output.status.success(), "{output:?}");
    change(&mut catalog).await?;
    assert_eq!(catalog.projects().len(), 2);
    assert!(catalog.projects()[0].sessions.is_empty());
    assert_ne!(catalog.projects()[0].id, project);
    assert_eq!(catalog.projects()[1].sessions[0].id, id);
    assert_eq!(access.recent_project(&project)?, first.canonicalize()?);
    writer.record_event(&AgentEvent::Text("another frame".into()))?;
    change(&mut catalog).await?;
    assert_eq!(access.events(&first, &id, 0)?.len(), 2);
    drop(writer);
    change(&mut catalog).await?;
    assert_eq!(
        catalog.projects()[1].sessions[0].activity,
        Activity::Stopped
    );
    let (owner, _) = access.claim(&first, Some(&id))?;
    change(&mut catalog).await?;
    assert_eq!(
        catalog.projects()[1].sessions[0].activity,
        Activity::Terminal
    );
    let owned_view = owner.project_catalog()?;
    assert_eq!(
        owned_view.projects()[1].sessions[0].activity,
        Activity::Stopped
    );
    drop(owner);
    // Even the original owner's view must not prolong its lease.
    let (_new, _) = access.claim(&first, Some(&id))?;
    assert!(access.forget_project(&project)?);
    change(&mut catalog).await?;
    assert_eq!(catalog.projects().len(), 1);
    assert!(access.recent_project(&project).is_err());
    assert_eq!(access.events(&first, &id, 0)?.len(), 2);
    Ok(())
}

#[tokio::test]
async fn unavailable_projects_can_be_forgotten_without_recreating_their_state() -> Test {
    let temp = tempfile::tempdir()?;
    let repo = temp.path().join("gone");
    fs::create_dir(&repo)?;
    let access = client(temp.path());
    let id = access.remember_project(&repo)?;
    let mut catalog = access.project_catalog()?;
    assert!(catalog.projects()[0].available);
    assert!(access.consent.existing_state_root(&repo)?.is_none());
    fs::remove_dir(&repo)?;
    change(&mut catalog).await?;
    assert!(!catalog.projects()[0].available);
    assert!(access.recent_project(&id).is_err());
    assert!(access.forget_project(&id)?);
    change(&mut catalog).await?;
    assert!(catalog.projects().is_empty());
    assert!(!repo.exists());
    Ok(())
}

#[test]
fn activity_uses_utc_milliseconds_and_skips_unrepresentable_timestamps() {
    use std::time::{Duration, SystemTime};
    let mut session = super::CatalogSession {
        id: "display".into(),
        created_at: 0,
        activity: super::Activity::Stopped,
        journal_len: 10,
        journal_modified: SystemTime::UNIX_EPOCH + Duration::from_millis(86_401_007),
    };
    assert_eq!(
        session.last_activity().as_deref(),
        Some("1970-01-02T00:00:01.007Z")
    );
    session.journal_modified = SystemTime::UNIX_EPOCH - Duration::from_secs(1);
    assert!(session.last_activity().is_none());
}
