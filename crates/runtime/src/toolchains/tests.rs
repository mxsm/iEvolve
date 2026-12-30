use super::*;
use crate::desktop::{ActionResult, Desktop, ProjectSetting, Prompts, test_client};
use std::{fs, time::Duration};

type Test = Result<(), Box<dyn std::error::Error>>;

fn name(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn reselecting_the_same_path_requires_a_new_identity() -> Test {
    let temp = tempfile::tempdir()?;
    let work = temp.path().join("work");
    let install = temp.path().join("tool folder");
    let previous = temp.path().join("previous");
    let second = temp.path().join("other project");
    for dir in [&work, &install, &second] {
        fs::create_dir(dir)?;
    }
    let paths = [name(&install)];
    let access = test_client(temp.path());
    let grant = SandboxToolGrant::prepare(&paths)?;
    assert!(fs::rename(&install, &previous).is_err());
    access.approve_sandbox_tools(&work, &grant)?;
    drop(grant);

    let reopened = test_client(temp.path());
    let guard = reopened.command_tools(&second)?;
    let before = serde_json::to_vec(&guard)?;
    let approvals = crate::SessionApprovals::default();
    approvals.begin("session", crate::PermissionMode::Ask, false);
    approvals.bind_tools(&guard);
    approvals.allow(crate::approvals::Action::Command {
        name: "shell".into(),
        arguments: r#"{"command":"fixture.cmd"}"#.into(),
        scope: String::new(),
        effects: vec![ievolve_core::Effect::Unknown],
    });
    approvals.begin("session", crate::PermissionMode::Ask, false);
    approvals.bind_tools(&reopened.command_tools(&second)?);
    assert_eq!(approvals.list().len(), 1);
    assert_eq!(guard.to_vec(), paths);
    fs::write(install.join("inside"), "updated")?;
    std::os::windows::fs::symlink_dir(&work, install.join("bin"))?;
    assert!(reopened.command_tools(&second).is_err());
    fs::remove_dir(install.join("bin"))?;
    assert!(fs::rename(&install, &previous).is_err());
    drop(guard);
    fs::rename(&install, &previous)?;
    assert!(matches!(
        reopened.sandbox_tools(&work),
        Err(AccessError::ToolsChanged)
    ));
    std::os::windows::fs::symlink_dir(&previous, &install)?;
    assert!(reopened.command_tools(&work).is_err());
    assert!(SandboxToolGrant::prepare(&paths).is_err());
    fs::remove_dir(&install)?;
    fs::create_dir(&install)?;
    assert!(reopened.command_tools(&work).is_err());
    reopened.set_sandbox_tools(&work, &paths)?;
    assert_eq!(access.sandbox_tools(&second)?, paths);
    approvals.begin("session", crate::PermissionMode::Ask, false);
    approvals.bind_tools(&access.command_tools(&second)?);
    assert!(approvals.list().is_empty());
    assert_ne!(before, serde_json::to_vec(&access.command_tools(&second)?)?);
    Ok(())
}

#[test]
fn unbound_or_incompatible_grants_cannot_be_replayed() -> Test {
    let temp = tempfile::tempdir()?;
    let access = test_client(temp.path());
    let work = temp.path().join("work");
    let tool = temp.path().join("tool");
    fs::create_dir(&work)?;
    fs::create_dir(&tool)?;
    let folders = [name(&tool)];
    access.set_sandbox_tools(&work, &folders)?;
    let record = access.consent.tool_record(&work)?;
    for field in ["backend", "architecture", "identities", "legacy"] {
        let mut changed = record.clone();
        let ToolRecord::Bound {
            backend,
            architecture,
            identities,
            ..
        } = &mut changed
        else {
            return Err("expected a Windows grant".into());
        };
        match field {
            "backend" => *backend = "something-else".into(),
            "architecture" => *architecture = "another-arch".into(),
            "identities" => identities.clear(),
            _ => changed = ToolRecord::Paths(folders.to_vec()),
        }
        access.consent.set_tool_record(&work, &changed)?;
        assert!(matches!(
            access.command_tools(&work),
            Err(AccessError::ToolsChanged)
        ));
        assert_eq!(access.consent.tool_record(&work)?, changed);
        access.set_sandbox_tools(&work, &[])?;
        assert_eq!(serde_json::to_string(&access.command_tools(&work)?)?, "[]");
    }
    Ok(())
}

#[tokio::test]
async fn desktop_review_holds_the_native_directory_and_exposes_stale_grants() -> Test {
    let temp = tempfile::tempdir()?;
    let access = test_client(temp.path());
    let work = temp.path().join("project");
    let dir = temp.path().join("Windows Tools");
    let old = temp.path().join("old");
    fs::create_dir(&work)?;
    fs::create_dir(&dir)?;
    let project = access.remember_project(&work)?;
    let prompts = Prompts::default();
    let desktop = Desktop::new(access.clone()).with_prompts(prompts.clone());
    for approve in [false, true] {
        let id = project.clone();
        let rev = desktop.project_settings(&id)?.data.revision;
        let client = desktop.clone();
        let paths = vec![name(&dir)];
        let handle = tokio::task::spawn_blocking(move || {
            client.change_setting(&id, &rev, ProjectSetting::Folders { paths }, || None)
        });
        let start = std::time::Instant::now();
        let prompt = loop {
            if let Some(p) = desktop.knowledge_review(&project)?.data {
                break p;
            }
            if handle.is_finished() || start.elapsed() > Duration::from_secs(8) {
                return Err("missing folder review".into());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        let fixed = fs::rename(&dir, &old).is_err();
        let approved = prompts.approve(&prompt.session, &prompt.id, &prompt.digest, approve);
        assert!(matches!(approved, ActionResult::Done { .. }));
        let result = handle.await?;
        assert!(fixed);
        assert_eq!(result.is_ok(), approve);
        assert_eq!(access.sandbox_tools(&work)?.len(), usize::from(approve));
    }
    let initial = desktop.project_settings(&project)?.data;
    assert!(!initial.folders_need_review);
    fs::rename(&dir, &old)?;
    fs::create_dir(&dir)?;
    let stale = desktop.project_settings(&project)?.data;
    assert!(stale.folders_need_review);
    assert_eq!(stale.folders, initial.folders);
    assert_ne!(stale.revision, initial.revision);
    access.set_sandbox_tools(&work, &[name(&dir)])?;
    let approved = desktop.project_settings(&project)?.data;
    assert!(!approved.folders_need_review);
    assert_ne!(approved.revision, initial.revision);
    Ok(())
}

#[test]
#[ignore = "requires native Windows process containers"]
fn a_replaced_tool_root_cannot_supply_an_offline_command() -> Test {
    let temp = tempfile::tempdir()?;
    let access = test_client(temp.path());
    let project = temp.path().join("project");
    let folder = temp.path().join("approved tools");
    fs::create_dir(&project)?;
    fs::create_dir(&folder)?;
    fs::write(folder.join("fixture.cmd"), "@echo reviewed\r\n")?;
    access.set_sandbox_tools(&project, &[name(&folder)])?;
    let run = || -> Result<String, Box<dyn std::error::Error>> {
        let grant = access.command_tools(&project)?;
        let (result, _) = ievolve_sandbox::ProjectSandbox::new(&project, &grant).run(
            vec![],
            "fixture.cmd",
            false,
            Duration::from_secs(30),
            || false,
        )?;
        assert_eq!(result.status, Some(0), "{result:?}");
        Ok(result.output.trim().to_owned())
    };
    assert_eq!(run()?, "reviewed");
    fs::rename(&folder, temp.path().join("old"))?;
    fs::create_dir(&folder)?;
    fs::write(folder.join("fixture.cmd"), "@echo replacement\r\n")?;
    assert!(
        matches!(run(), Err(e) if matches!(e.downcast_ref::<AccessError>(), Some(AccessError::ToolsChanged)))
    );
    access.set_sandbox_tools(&project, &[name(&folder)])?;
    assert_eq!(run()?, "replacement");
    Ok(())
}
