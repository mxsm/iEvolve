use super::settings::{Check, cart};
use super::*;
use crate::desktop::{ApprovalRequest, Prompts, StartupMode, TaskRemedy};
use serde_json::json;

#[tokio::test]
async fn reopening_in_read_only_mode_refuses_model_writes_and_commands() -> Result {
    for (tool, args) in [
        ("write", json!({"path":"note","content":"changed"})),
        (
            "shell",
            json!({"command":"echo changed > note","background":false}),
        ),
    ] {
        let temp = tempfile::tempdir()?;
        let server = MockServer::start().await;
        let vault = Arc::new(FakeStore::default());
        vault.save(NAME, &FAKE.into())?;
        let access = temporary(temp.path(), &server, vault);
        let project = temp.path().join("cart");
        fs::create_dir(&project)?;
        let key = access.remember_project(&project)?;
        access.set(&project, true)?;
        let initial = Desktop::new(access.clone());
        assert!(matches!(
            initial.act(Action::FinishSetup {
                revision: initial.preferences()?.data.revision,
                project: Some(key.clone()),
                read_only: true,
                set_default: None,
            }),
            ActionResult::Done { .. }
        ));
        let desktop = Desktop::new(access);
        Mock::given(method("POST")).and(path("/v1/responses"))
          .respond_with(answer_with_calls(json!([{"type":"function_call","name":tool,"call_id":tool,"arguments":args.to_string()}])))
          .up_to_n_times(1).expect(1).mount(&server).await;
        Mock::given(method("POST")).and(path("/v1/responses"))
          .respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done"}]}])))
          .up_to_n_times(1).mount(&server).await;
        let rev = desktop.home(home(&key))?.data.revision.ok_or("revision")?;
        let ActionResult::Done { session: Some(id) } = desktop.act(start(&key, &rev, vec![]))
        else {
            return Err("no session".into());
        };
        await_task(&desktop, &id).await?;
        assert!(!project.join("note").try_exists()?);
        let calls = server.received_requests().await.ok_or("requests")?;
        let body: serde_json::Value = calls[0].body_json()?;
        assert!(
            body["tools"]
                .as_array()
                .ok_or("tools")?
                .iter()
                .any(|t| t["name"] == tool)
        );
        // Keep the existing model contract and verify denial at execution time.
        assert_eq!(calls.len(), 2);
        let denial = if tool == "write" {
            "Workspace writes are disabled."
        } else {
            "The command was not run."
        };
        assert!(
            std::str::from_utf8(&calls[1].body)?.contains(denial),
            "{tool} denial missing"
        );
    }
    Ok(())
}

#[tokio::test]
async fn first_task_after_setup() -> Result {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-setup.json");
    cart(&path, None, Check::Setup).await
}

#[cfg(all(feature = "learning", feature = "live"))]
#[tokio::test]
#[ignore = "One paid read-only turn after desktop setup"]
async fn record_desktop_setup() -> Result {
    let path = std::env::var_os("IEVOLVE_TEST_DIALOG_RECORD").ok_or("missing destination")?;
    assert!(!Path::new(&path).try_exists()?);
    cart(
        Path::new(&path),
        Some(super::super::practice::example_provider),
        Check::Setup,
    )
    .await
}

async fn next_request(prompts: &Prompts) -> Result<ApprovalRequest> {
    let review = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(request) = prompts.approval() {
                break request;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await?;
    Ok(review)
}

async fn enable_file_review(
    desktop: &Desktop,
    prompts: &Prompts,
    key: &str,
) -> Result<ApprovalRequest> {
    assert!(matches!(
        desktop.act(Action::FinishSetup {
            revision: desktop.preferences()?.data.revision,
            project: Some(key.into()),
            read_only: true,
            set_default: None,
        }),
        ActionResult::Done { .. }
    ));

    let client = desktop.clone();
    let change = Action::ReviewFiles {
        revision: desktop.preferences()?.data.revision,
        project: key.into(),
        set_default: false,
    };
    let setup = tokio::task::spawn_blocking(move || client.act(change));
    let review = next_request(prompts).await?;
    assert!(review.sandbox.as_ref().is_some_and(|s| s.files_only));
    assert!(matches!(
        prompts.approve(&review.session, &review.id, &review.digest, true),
        ActionResult::Done { .. }
    ));
    assert!(matches!(setup.await?, ActionResult::Done { .. }));
    assert_eq!(
        desktop.preferences()?.data.values.startup,
        StartupMode::FileReview
    );

    Ok(review)
}

fn start_ask(desktop: &Desktop, key: &str, files_only: Option<bool>) -> Result<String> {
    let view = desktop
        .home(HomeArgs {
            mode: Some(GrantMode::Each),
            ..home(key)
        })?
        .data;
    assert_eq!(view.files_only, files_only);
    let mut action = start(key, &view.revision.ok_or("revision")?, vec![]);
    if let Action::Start { mode, .. } = &mut action {
        *mode = GrantMode::Each;
    }
    let ActionResult::Done { session: Some(id) } = desktop.act(action) else {
        return Err("no task".into());
    };
    Ok(id)
}

#[tokio::test]
async fn file_review_persists_a_command_ceiling_and_keeps_edits_undoable() -> Result {
    use ievolve_core::{AgentEvent, CheckShell, Verdict};

    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("notes");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    access.set_collection(&project, false)?;
    let prompts = Prompts::default();
    let desktop = Desktop::new(access.clone()).with_prompts(prompts.clone());
    let review = enable_file_review(&desktop, &prompts, &key).await?;
    fs::write(
        project.join("ievolve-checks.json"),
        serde_json::to_vec(&json!([{
            "command":"exit 0", "requirement":"Confirm edit", "shell":CheckShell::native()
        }]))?,
    )?;
    for (id, tool, args) in [
        (
            "proposal",
            "write",
            json!({"path":"note","content":"exact\n"}),
        ),
        (
            "foreground",
            "shell",
            json!({"command":"exit 0","background":false}),
        ),
        (
            "background",
            "shell",
            json!({"command":"exit 0","background":true}),
        ),
        ("check", "run_check", json!({"command":"exit 0"})),
    ] {
        Mock::given(method("POST")).and(path("/v1/responses"))
            .respond_with(answer_with_calls(json!([{"type":"function_call","name":tool,"call_id":id,"arguments":args.to_string()}])))
            .up_to_n_times(1).expect(1).mount(&server).await;
    }
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done"}]}])))
        .up_to_n_times(1).mount(&server).await;

    let id = start_ask(&desktop, &key, Some(true))?;
    let edit = next_request(&prompts).await?;
    assert_eq!(edit.session, id);
    assert!(
        edit.facts
            .iter()
            .any(|f| f.label == "after" && f.value.contains("exact"))
    );
    assert!(!project.join("note").exists());
    assert!(matches!(
        prompts.approve(&id, &review.id, &review.digest, true),
        ActionResult::Stale
    ));
    assert!(matches!(
        prompts.approve(&id, &edit.id, &edit.digest, true),
        ActionResult::Done { .. }
    ));
    tokio::time::timeout(Duration::from_secs(15), await_task(&desktop, &id)).await??;
    assert_eq!(fs::read_to_string(project.join("note"))?, "exact\n");
    assert!(prompts.approval().is_none());
    let sid = id.split_once('-').ok_or("route")?.1;
    let events = access.events(&project, sid, 0)?;
    for expected in ["foreground", "background", "check"] {
        assert!(
            events.iter().any(
                |u| matches!(&u.event, AgentEvent::ToolFinished {id,ok:false} if id == expected)
            ),
            "{expected}"
        );
    }
    assert!(events.iter().any(|u| matches!(&u.event, AgentEvent::Checked(result)
        if result.verdict == Verdict::NotVerified && result.duration_ms == 0 && result.evidence.is_none()
        && result.output.contains("commands_disabled"))));
    let state = access.consent.state_root(&project, false)?;
    let locked = || -> Result {
        let journal = ievolve_supervisor::Session::open(&state, &*access.credentials, Some(sid))?;
        assert!(journal.files_only());
        Ok(())
    };
    locked()?;
    let reopened = Desktop::new(access.clone()).with_prompts(prompts.clone());
    let page = reopened.session(&id)?;
    assert_eq!(page.data.data.files_only, Some(true));
    assert!(matches!(
        reopened.act(Action::Undo {
            id: id.clone(),
            message: 1,
            after: page.seq
        }),
        ActionResult::Done { .. }
    ));
    assert!(!project.join("note").exists());
    locked()?;
    Ok(())
}

#[tokio::test]
async fn file_review_restricts_a_retry_of_a_previous_chat_and_later_messages() -> Result {
    use ievolve_core::AgentEvent;
    use wiremock::ResponseTemplate;

    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("notes");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    access.set_collection(&project, false)?;
    let prompts = Prompts::default();
    let desktop = Desktop::new(access.clone()).with_prompts(prompts.clone());
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"error":{"code":"invalid_api_key","message":"Stopped"}})),
        )
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    let id = start_ask(&desktop, &key, None)?;
    await_task(&desktop, &id).await?;
    let sid = id.split_once('-').ok_or("route")?.1;
    let state = access.consent.state_root(&project, false)?;
    let locked = || -> Result<bool> {
        Ok(
            ievolve_supervisor::Session::open(&state, &*access.credentials, Some(sid))?
                .files_only(),
        )
    };
    assert!(!locked()?);
    enable_file_review(&desktop, &prompts, &key).await?;
    for call in ["retry", "follow_up"] {
        let client = Desktop::new(access.clone()).with_prompts(prompts.clone());
        let action = if call == "retry" {
            Action::RecoverTask {
                id: id.clone(),
                after: client.session(&id)?.seq,
                choice: TaskRemedy::Retry,
            }
        } else {
            Action::Message {
                id: id.clone(),
                text: "Continue in this chat".into(),
                queue: false,
                pasted: None,
                model_choice: None,
                after: None,
            }
        };
        Mock::given(method("POST"))
            .and(path("/v1/responses"))
            .respond_with(answer_with_calls(json!([{
                "type":"function_call", "name":"shell", "call_id":call,
                "arguments":json!({"command":"exit 0","background":false}).to_string()
            }])))
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST")).and(path("/v1/responses"))
            .respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done"}]}])))
            .up_to_n_times(1).expect(1).mount(&server).await;
        client.guard_window(&action)?;
        let result = client.act(action);
        assert!(matches!(result, ActionResult::Done { .. }), "{result:?}");
        tokio::time::timeout(Duration::from_secs(15), await_task(&client, &id)).await??;
        assert!(locked()?, "mode missing after {call}");
        assert!(prompts.approval().is_none());
        assert!(
            access
                .events(&project, sid, 0)?
                .iter()
                .any(|u| matches!(&u.event, AgentEvent::ToolFinished {id,ok:false} if id == call)),
            "{call}"
        );
    }
    assert_eq!(server.received_requests().await.ok_or("requests")?.len(), 5);
    Ok(())
}

#[tokio::test]
async fn pause_withdraws_a_file_only_approval_in_every_window() -> Result {
    use crate::desktop::RunControl;
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("notes");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    access.set_collection(&project, false)?;
    let prompts = Prompts::default();
    let desktop = Desktop::new(access.clone()).with_prompts(prompts.clone());
    enable_file_review(&desktop, &prompts, &key).await?;
    let args = json!({"path":"note","content":"proposed"}).to_string();
    for response in [
        json!([{"type":"function_call","name":"write","call_id":"proposal","arguments":args}]),
        json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done"}]}]),
    ] {
        Mock::given(method("POST"))
            .and(path("/v1/responses"))
            .respond_with(answer_with_calls(response))
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    let id = start_ask(&desktop, &key, Some(true))?;
    let edit = next_request(&prompts).await?;
    assert_eq!(edit.session, id);
    let Some(RunControl::Running { token }) = desktop.session(&id)?.data.data.run_control else {
        return Err("not running".into());
    };
    assert!(matches!(
        desktop.act(Action::PauseRun {
            id: id.clone(),
            token
        }),
        ActionResult::Done { .. }
    ));
    assert!(prompts.approval().is_none());
    assert!(matches!(
        prompts.approve(&id, &edit.id, &edit.digest, true),
        ActionResult::Stale
    ));
    let token = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(view) = desktop.session(&id)
                && let Some(RunControl::Paused { token }) = view.data.data.run_control
            {
                break token;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    assert!(matches!(
        desktop.act(Action::ResumeRun {
            id: id.clone(),
            token
        }),
        ActionResult::Done { .. }
    ));
    await_task(&desktop, &id).await?;
    assert!(!project.join("note").exists());
    assert_eq!(
        Desktop::new(access).session(&id)?.data.data.files_only,
        Some(true)
    );
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 2);
    assert!(std::str::from_utf8(&requests[1].body)?.contains("skipped_paused"));
    Ok(())
}
