use super::*;
use std::fs;
type Test = Result<(), Box<dyn std::error::Error>>;

fn pending(root: &Path) -> io::Result<Pending> {
    let base = review::snapshot(root)?;
    Ok(Pending {
        needs_packs: false,
        base: fingerprint(&base)?,
        goal: "Change retries to five".into(),
        changes: vec![("client.ini".into(), "retries=3".into())],
        checks: vec![Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "exact".into(),
            command: "grep -qx retries=5 client.ini".into(),
        }],
        initial_seconds: 120,
        seconds: 42,
        turns: 3,
        tokens: 250000,
    })
}

#[test]
fn an_isolated_recovery_cannot_drop_the_original_pack_requirements() -> Test {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("cart");
    fs::create_dir(&root)?;
    let mut draft = pending(&root)?;
    let old = serde_json::to_vec(&draft)?;
    assert!(!std::str::from_utf8(&old)?.contains("needs_packs"));
    assert_eq!(serde_json::from_slice::<Pending>(&old)?, draft);
    draft.needs_packs = true;
    for mode in [Recovery::Continue, Recovery::Restart] {
        assert!(draft.prepare(&root, mode).is_err());
    }
    Ok(())
}

#[test]
fn a_resumed_run_keeps_only_the_users_hooks() -> Test {
    let tmp = tempfile::tempdir()?;
    let [home, copy, project] = ["home", "copy", "project"].map(|name| tmp.path().join(name));
    fs::create_dir(&home)?;
    fs::create_dir_all(project.join(".ievolve"))?;
    fs::write(project.join(".ievolve/hooks.json"), "from the repository")?;
    keep_hooks(&home, &copy, &project)?;
    assert!(!copy.exists());
    fs::write(home.join("hooks.json"), "from the user")?;
    keep_hooks(&home, &copy, &project)?;
    assert_eq!(
        fs::read_to_string(copy.join("hooks.json"))?,
        "from the user"
    );
    Ok(())
}

#[test]
fn continuing_spends_the_balance_once_and_restarting_uses_a_clean_copy() -> Test {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("project");
    let other = tmp.path().join("other");
    fs::create_dir(&root)?;
    fs::create_dir(&other)?;
    let file = root.join("client.ini");
    fs::write(&file, "retries=2")?;
    let access = super::super::tests::isolated(tmp.path())?;
    let id = access.save_agent_receipt(&root, &Usage::default(), Verdict::Failed)?;
    let draft = pending(&root)?;
    draft.save(&access, &root, &id)?;
    assert!(Pending::load(&access, &other, &id).is_err());
    assert!(Pending::load(&access, &root, "../bad").is_err());
    let restored = Pending::load(&access, &root, &id)?;
    assert_eq!(restored, draft);
    let (files, limits) = restored.prepare(&root, Recovery::Continue)?;
    assert_eq!(files, draft.changes);
    assert_eq!(
        (limits.seconds, limits.turns, limits.tokens),
        (42, 3, 250000)
    );
    let (clean, limits) = restored.prepare(&root, Recovery::Restart)?;
    assert_eq!(clean, review::snapshot(&root)?);
    assert_eq!(limits.seconds, 120);
    fs::write(&file, "user edit")?;
    assert!(restored.prepare(&root, Recovery::Continue).is_err());
    assert!(restored.prepare(&root, Recovery::Restart).is_err());
    fs::write(&file, "retries=2")?;
    restored.reserve(&access, &root, &id)?;
    assert!(restored.reserve(&access, &root, &id).is_err());
    let spent = Pending::load(&access, &root, &id)?;
    assert!(spent.prepare(&root, Recovery::Continue).is_err());
    assert!(spent.prepare(&root, Recovery::Restart).is_ok());
    access.delete_agent_run(&root, &id)?;
    assert!(Pending::load(&access, &root, &id).is_err());
    assert_eq!(fs::read_to_string(&file)?, "retries=2");
    Ok(())
}
#[test]
#[ignore = "verifies and restores failed and interrupted proposals in a local command runner"]
fn failed_and_interrupted_proposals_preserve_the_original_checks_and_edits() -> Test {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("project");
    fs::create_dir(&root)?;
    fs::write(root.join("client.ini"), "retries=2")?;
    let access = super::super::tests::isolated(tmp.path())?;
    let draft = pending(&root)?;
    let original = review::snapshot(&root)?;
    for (stop, exit, expected) in [
        ("end_turn", 0, Verdict::Failed),
        ("interrupted", 137, Verdict::NotVerified),
    ] {
        let deadline = Instant::now() + Duration::from_secs(30);
        let attempt = Attempt {
            stop: stop.into(),
            trace: vec![],
            changes: draft.changes.clone(),
            status: ievolve_commands::Update {
                status: Some(exit),
                unsupported: false,
                output: String::new(),
            },
        };
        let usage = Usage {
            requests: 2,
            total_tokens: Some(1300),
        };
        let result = access
            .verify_agent(
                &root,
                original.clone(),
                attempt,
                usage,
                review::Checks {
                    required: &draft.checks,
                    tools: &[],
                    deadline,
                },
            )?
            .preserve(
                &access,
                &draft.goal,
                &draft.checks,
                60,
                deadline,
                crate::Limits {
                    turns: 5,
                    ..crate::DEFAULT_LIMITS
                },
            )?;
        assert_eq!(result.verdict(), expected);
        let saved = Pending::load(&access, &root, &result.id)?;
        assert_eq!(saved.turns, 3);
        assert_eq!(saved.tokens, crate::DEFAULT_LIMITS.tokens - 1300);
        assert!(saved.seconds > 0 && saved.seconds < 30);
        assert_eq!(saved.checks, draft.checks);
        assert_eq!(saved.changes, draft.changes);
        assert!(result.accept(&access).is_err());
        let project = tmp.path().join(stop);
        materialize(&project, &saved.prepare(&root, Recovery::Continue)?.0)?;
        assert_eq!(collect(&original, &project)?, draft.changes);
        assert_eq!(review::snapshot(&root)?, original);
    }
    Ok(())
}

#[test]
fn never_materialize_parent_paths_or_inject_cloud_secrets() -> Test {
    let tmp = tempfile::tempdir()?;
    assert!(
        materialize(
            &tmp.path().join("project"),
            &vec![("../outside".into(), "bad".into())]
        )
        .is_err()
    );
    assert!(!tmp.path().join("outside").exists());
    let transient = Transient::default();
    assert!(transient.save("openai", &"sentinel".into()).is_err());
    assert!(transient.get("openai").is_err());
    Ok(())
}

#[cfg(feature = "live")]
#[test]
#[ignore = "requires the pinned DSH installation and local Ollama"]
fn recover_local_edit_after_interrupting_a_real_worker() -> Test {
    struct Stop {
        edit: Option<Value>,
        done: bool,
    }
    impl Controller for Stop {
        fn approve(&mut self, request: &Value) -> bool {
            request["read_only"] == true
        }
        fn cancelled(&self) -> bool {
            self.done
        }
        fn progress(&mut self, update: &Value) {
            if update["title"] == "edit" {
                self.edit = update.get("toolCallId").cloned();
            }
            if self.edit.is_some()
                && self.edit.as_ref() == update.get("toolCallId")
                && update["status"] == "completed"
            {
                self.done = true;
            }
        }
    }
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("project");
    fs::create_dir(&root)?;
    let access = super::super::tests::isolated(tmp.path())?;
    let example: Value = serde_json::from_str(include_str!(
        "../../../../../../tests/fixtures/acp/dsh-local.json"
    ))?;
    let tasks: Value = serde_json::from_str(include_str!(
        "../../../../../../tests/fixtures/model-tasks/tasks.json"
    ))?;
    let before = tasks[0]["files"]["client.ini"]
        .as_str()
        .ok_or("no example")?;
    let file = root.join("client.ini");
    fs::write(&file, before)?;
    let installation = std::env::var("IEVOLVE_TEST_DSH")?;
    let goal = example["messages"][4]["message"]["params"]["prompt"][0]["text"]
        .as_str()
        .ok_or("no goal")?;
    let task = Task {
        installation: &installation,
        goal,
        checks: vec![serde_json::from_value(example["check"].clone())?],
        limit: Duration::from_secs(420),
    };
    let mut stop = Stop {
        edit: None,
        done: false,
    };
    let run = access.local_dsh(&root, task, &mut stop)?;
    assert!(stop.done);
    assert_eq!(run.verdict(), Verdict::NotVerified);
    assert_eq!(run.attempt().changes.len(), 1);
    assert_eq!(fs::read_to_string(&file)?, before);
    let record = std::env::var_os("IEVOLVE_TEST_RECOVERY_RECORD").map(PathBuf::from);
    let mut user = crate::agents::tests::Observer::default();
    let recovered = access.recover_agent(
        &root,
        &run.id,
        Recovery::Continue,
        record.as_deref(),
        &mut user,
    )?;
    assert_eq!(fs::read_to_string(&file)?, before);
    assert_eq!(
        recovered.verdict(),
        Verdict::Passed,
        "stop {}",
        recovered.attempt().stop
    );
    recovered.accept(&access)?;
    assert_eq!(
        fs::read_to_string(&file)?,
        before.replace("retries = 2", "retries = 5")
    );
    access.delete_agent_run(&root, &run.id)?;
    Ok(())
}

#[cfg(feature = "live")]
#[test]
#[ignore = "requires local Ollama for a direct handoff"]
fn resume_a_saved_example_with_ollama() -> Test {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("project");
    fs::create_dir(&root)?;
    let access = super::super::tests::isolated(tmp.path())?;
    let example: Value = serde_json::from_str(include_str!(
        "../../../../../../tests/fixtures/acp/dsh-local.json"
    ))?;
    let tasks: Value = serde_json::from_str(include_str!(
        "../../../../../../tests/fixtures/model-tasks/tasks.json"
    ))?;
    let before = tasks[0]["files"]["client.ini"]
        .as_str()
        .ok_or("no example")?;
    let file = root.join("client.ini");
    fs::write(&file, before)?;
    let mut draft = pending(&root)?;
    draft.goal = example["messages"][4]["message"]["params"]["prompt"][0]["text"]
        .as_str()
        .ok_or("no goal")?
        .into();
    draft.changes = vec![(
        "client.ini".into(),
        before.replace("retries = 2", "retries = 5"),
    )];
    draft.checks = vec![serde_json::from_value(example["check"].clone())?];
    let id = access.save_agent_receipt(&root, &Usage::default(), Verdict::NotVerified)?;
    draft.save(&access, &root, &id)?;
    let record = std::env::var_os("IEVOLVE_TEST_RECOVERY_RECORD").map(PathBuf::from);
    let mut user = crate::agents::tests::Observer::default();
    let run = access.recover_agent(&root, &id, Recovery::Continue, record.as_deref(), &mut user)?;
    assert_eq!(
        run.verdict(),
        Verdict::Passed,
        "stop {}",
        run.attempt().stop
    );
    assert_eq!(run.usage.requests, 0);
    Ok(())
}
#[cfg(feature = "live")]
#[test]
#[ignore = "requires local Ollama to repair a partial edit"]
fn complete_partial_change_with_local_agent() -> Test {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("project");
    fs::create_dir(&root)?;
    let access = super::super::tests::isolated(tmp.path())?;
    let file = root.join("client.ini");
    fs::write(&file, "retries=2")?;
    let mut draft = pending(&root)?;
    draft.goal = PARTIAL_TASK.into();
    draft.seconds = 110;
    let id = access.save_agent_receipt(&root, &Usage::default(), Verdict::Failed)?;
    draft.save(&access, &root, &id)?;
    let record = std::env::var_os("IEVOLVE_TEST_RECOVERY_RECORD").map(PathBuf::from);
    let mut user = crate::agents::tests::Observer::default();
    let run = access.recover_agent(&root, &id, Recovery::Continue, record.as_deref(), &mut user)?;
    assert_eq!(
        run.verdict(),
        Verdict::Passed,
        "stop {}",
        run.attempt().stop
    );
    assert!(run.usage.requests > 0 && run.usage.requests <= draft.turns);
    assert_eq!(fs::read_to_string(&file)?, "retries=2");
    run.accept(&access)?;
    assert_eq!(fs::read_to_string(&file)?, "retries=5");
    Ok(())
}

const PARTIAL_TASK: &str = "Read client.ini. Use edit to replace exactly retries=3 with retries=5. Leave every other byte unchanged. Do not run any commands. After editing reply with the new retry count.";

#[tokio::test]
async fn replay_partial_recovery_from_saved_bytes() -> Test {
    use ievolve_core::{ItemKind, ModelEvent, ModelProvider, NewInput};
    use ievolve_model::{Recording, Replay};
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("project");
    fs::create_dir(&root)?;
    fs::write(root.join("client.ini"), "retries=2")?;
    let mut draft = pending(&root)?;
    draft.goal = PARTIAL_TASK.into();
    let mut contents = draft.prepare(&root, Recovery::Continue)?.0[0].1.clone();
    let record = Recording::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/agent-recovery.json"),
    )?;
    assert_eq!(record.model, crate::LOCAL_MODEL);
    assert_eq!(record.turns.len(), 3);
    let mut request = record.turns[0].request.clone();
    let replay = Replay::new(record)?;
    *request.items.last_mut().ok_or("missing goal")? =
        replay.encode(NewInput::User(draft.native_goal(true)?))?;
    let mut calls = vec![];
    for _ in 0..3 {
        let mut stream = replay.stream(&request).await?;
        let mut response = vec![];
        while let Some(event) = stream.next().await {
            if let ModelEvent::Item(item) = event? {
                response.push(item);
            }
        }
        drop(stream);
        for item in response {
            let kind = item.kind()?;
            request.items.push(item);
            if let ItemKind::ToolCall {
                call_id,
                name,
                arguments,
            } = kind
            {
                let args: Value = serde_json::from_str(&arguments)?;
                assert_eq!(args["path"], "client.ini");
                let output = match name.as_str() {
                    "read" => format!("1: {contents}\n"),
                    "edit" if calls == ["read"] => {
                        let change: ievolve_tools::Change = serde_json::from_str(&arguments)?;
                        contents =
                            String::from_utf8(change.replacement(Some(contents.as_bytes()))?)?;
                        "File updated.".into()
                    }
                    _ => return Err("unexpected tool or read order".into()),
                };
                calls.push(name);
                request
                    .items
                    .push(replay.encode(NewInput::ToolResult { call_id, output })?);
            }
        }
    }
    assert_eq!(replay.remaining()?, 0);
    assert_eq!(calls, ["read", "edit"]);
    assert_eq!(contents, "retries=5");
    assert_eq!(fs::read_to_string(root.join("client.ini"))?, "retries=2");
    Ok(())
}
