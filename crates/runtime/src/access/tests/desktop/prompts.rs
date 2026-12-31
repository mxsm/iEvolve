use super::*;
use crate::desktop::Prompts;
use serde_json::json;

#[tokio::test]
async fn a_cart_question_replays_without_a_permission_or_edit() -> Result {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-question.json");
    question(&path, None).await
}

#[cfg(all(feature = "learning", feature = "live"))]
#[tokio::test]
#[ignore = "One paid desktop question on the example cart"]
async fn record_desktop_question() -> Result {
    let path = std::env::var_os("IEVOLVE_TEST_DIALOG_RECORD").ok_or("missing destination")?;
    assert!(!Path::new(&path).try_exists()?);
    question(
        Path::new(&path),
        Some(super::super::practice::example_provider),
    )
    .await
}

async fn question(path: &Path, live: Option<Provider>) -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault)
        .with_model(crate::select("gpt-6-luna", Some("none"))?);
    let project = temp.path().join("cart");
    fs::create_dir(&project)?;
    let source =
        include_str!("../../../../../../tests/fixtures/js-cart/cart.js").replace("\r\n", "\n");
    fs::write(project.join("cart.js"), &source)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    let (access, record) = if let Some(provider) = live {
        (
            provider(access)?,
            Some(crate::review::recording(&project.canonicalize()?, path)?),
        )
    } else {
        let recording = Recording::load(path)?;
        super::super::interface::replay_responses(&server, &recording).await;
        (access.for_recording(&recording), None)
    };
    let inbox = Prompts::default();
    let mut desktop = Desktop::new(access.clone()).with_prompts(inbox.clone());
    desktop.example(record);
    let goal = "Ask me which cart field to report using ask_user with options cents and quantity. Then reply with only the field I chose. Do not use other tools.";
    let revision = desktop
        .home(HomeArgs {
            text: Some(goal.into()),
            ..home(&key)
        })?
        .data
        .revision
        .ok_or("revision")?;
    let mut action = start(&key, &revision, vec![]);
    if let Action::Start { text, .. } = &mut action {
        *text = goal.into();
    }
    let ActionResult::Done { session: Some(id) } = desktop.act(action) else {
        return Err("start".into());
    };
    let mut answers = 0;
    tokio::time::timeout(Duration::from_secs(105), async {
        loop {
            let row = desktop
                .projects()?
                .data
                .into_iter()
                .flat_map(|p| p.sessions)
                .find(|s| s.id == id);
            match row.map(|r| r.status) {
                Some(Status::Ask) => {
                    let SessionItem::Question {
                        request,
                        digest,
                        options,
                        ..
                    } = next(&desktop, &id).await?
                    else {
                        return Err("unexpected approval".into());
                    };
                    assert!(matches!(
                        inbox.approve(&id, &request, &digest, true),
                        ActionResult::Stale
                    ));
                    let text = options.into_iter().find(|s| s == "quantity");
                    assert!(matches!(
                        desktop.act(Action::Answer {
                            id: id.clone(),
                            request,
                            digest,
                            text
                        }),
                        ActionResult::Done { .. }
                    ));
                    answers += 1;
                }
                Some(Status::Idle | Status::Bad) => break,
                _ => {}
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await??;
    let sid = id.split_once('-').ok_or("route")?.1;
    let events = access.events(&project, sid, 0)?;
    verify_requests(live, &server, &events, path).await?;
    assert_eq!(answers, 1);
    assert!(inbox.approval().is_none());
    assert!(
        !events
            .iter()
            .any(|u| matches!(u.event, ievolve_core::AgentEvent::ApprovalRequested { .. }))
    );
    let reopened = Desktop::new(access).session(&id)?;
    assert!(
        reopened
            .data
            .data
            .items
            .iter()
            .any(|i| matches!(i,SessionItem::Text{text} if text.trim()=="quantity"))
    );
    assert_eq!(fs::read_to_string(project.join("cart.js"))?, source);
    assert_eq!(fs::read_dir(&project)?.count(), 1);
    Ok(())
}

pub(super) async fn verify_requests(
    live: Option<Provider>,
    server: &MockServer,
    events: &[crate::Update],
    path: &Path,
) -> Result {
    if live.is_some() {
        let (mut n, mut input, mut output, mut cost) = (0, 0, 0, 0);
        for update in events {
            if let ievolve_core::AgentEvent::Usage {
                tokens,
                usd_micros: Some(usd),
            } = &update.event
            {
                n += 1;
                input += tokens.input;
                output += tokens.output;
                cost += usd;
            }
        }
        eprintln!(
            "Desktop, {n} receipts, {cost} microdollars, {input} input and {output} output tokens"
        );
    }
    let recording = Recording::load(path)?;
    if live.is_none() {
        let requests = server.received_requests().await.ok_or("requests")?;
        assert_eq!(requests.len(), recording.turns.len());
        for (actual, turn) in requests.iter().zip(&recording.turns) {
            assert!(actual.body == response_body(&turn.request)?);
        }
    }
    Ok(())
}

#[tokio::test]
#[ignore = "runs the example cart check in the local command runner"]
async fn replay_desktop_annotation() -> Result {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-annotation.json");
    annotation(&path, None).await
}

#[cfg(all(feature = "learning", feature = "live"))]
#[tokio::test]
#[ignore = "One paid edit on the example cart"]
async fn record_desktop_annotation() -> Result {
    let path = std::env::var_os("IEVOLVE_TEST_DIALOG_RECORD").ok_or("missing destination")?;
    assert!(!Path::new(&path).try_exists()?);
    annotation(
        Path::new(&path),
        Some(super::super::practice::example_provider),
    )
    .await
}

async fn annotation(path: &Path, live: Option<Provider>) -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault)
        .with_model(crate::select("gpt-6-luna", Some("none"))?);
    let project = temp.path().join("cart");
    fs::create_dir(&project)?;
    let source =
        include_str!("../../../../../../tests/fixtures/js-cart/cart.js").replace("\r\n", "\n");
    fs::write(project.join("cart.js"), &source)?;
    fs::write(
        project.join("ievolve-checks.json"),
        r#"[{"requirement":"Record the quantity field","command":"grep -x quantity field.txt"}]"#,
    )?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    let (access, record) = if let Some(provider) = live {
        (
            provider(access)?,
            Some(crate::review::recording(&project.canonicalize()?, path)?),
        )
    } else {
        let recording = Recording::load(path)?;
        super::super::interface::replay_responses(&server, &recording).await;
        (access.for_recording(&recording), None)
    };
    let inbox = Prompts::default();
    let mut desktop = Desktop::new(access.clone()).with_prompts(inbox.clone());
    desktop.example(record);
    let goal = "Use write once to create field.txt containing the single word quantity followed by a newline. Do not call any other tools. In your final answer include the requested JSON line linking this file to requirement 1.";
    let revision = desktop
        .home(HomeArgs {
            text: Some(goal.into()),
            mode: Some(GrantMode::Each),
            ..home(&key)
        })?
        .data
        .revision
        .ok_or("revision")?;
    let mut action = start(&key, &revision, vec![]);
    if let Action::Start { mode, text, .. } = &mut action {
        *mode = GrantMode::Each;
        *text = goal.into();
    }
    let ActionResult::Done { session: Some(id) } = desktop.act(action) else {
        return Err("start".into());
    };
    let mut approvals = 0;
    tokio::time::timeout(Duration::from_secs(105), async {
        loop {
            if let Some(request) = inbox.approval() {
                let has = |label: &str, value: &str| {
                    request
                        .facts
                        .iter()
                        .any(|fact| fact.label == label && fact.value == value)
                };
                let allow = match approvals {
                    0 => {
                        has("write", "field.txt")
                            && has("after", r#""quantity\n""#)
                            && request
                                .facts
                                .iter()
                                .all(|f| matches!(f.label.as_str(), "write" | "after" | "request"))
                    }
                    1 => has(
                        "request",
                        r#"run_check {\"command\":\"grep -x quantity field.txt\"}"#,
                    ),
                    _ => false,
                };
                assert!(matches!(
                    inbox.approve(&id, &request.id, &request.digest, allow),
                    ActionResult::Done { .. }
                ));
                approvals += 1;
            } else if desktop
                .projects()?
                .data
                .iter()
                .flat_map(|p| &p.sessions)
                .any(|s| s.id == id && matches!(s.status, Status::Idle | Status::Bad))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok::<_, crate::Refusal>(())
    })
    .await??;
    let sid = id.split_once('-').ok_or("route")?.1;
    let events = access.events(&project, sid, 0)?;
    verify_requests(live, &server, &events, path).await?;
    assert_eq!(approvals, 2);
    assert_eq!(fs::read_to_string(project.join("cart.js"))?, source);
    assert_eq!(fs::read_to_string(project.join("field.txt"))?, "quantity\n");
    assert_eq!(fs::read_dir(&project)?.count(), 3);
    let session = Desktop::new(access).session(&id)?.data;
    assert_eq!(session.files.len(), 1);
    assert_eq!(session.files[0].data.why, "Record the quantity field");
    assert_eq!(session.files[0].edited, Some(false));
    let session = session.data;
    assert_eq!(session.commands.len(), 1);
    assert_eq!(session.commands[0].cmd, "grep -x quantity field.txt");
    assert_eq!(session.checks.passed, 1);
    assert_eq!(session.checks.total, 1);
    assert!(matches!(
        session.verdict,
        Some(crate::desktop::CheckOutcome::Passed)
    ));
    assert!(events.iter().any(|update| matches!(
        update.event,
        ievolve_core::AgentEvent::Summary {
            verdict: ievolve_core::Verdict::Passed,
            ..
        }
    )));
    Ok(())
}

async fn next(
    desktop: &Desktop,
    id: &str,
) -> std::result::Result<SessionItem, Box<dyn std::error::Error>> {
    Ok(tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Ok(view) = desktop.session(id)
                && let Some(item) = view.data.data.items.into_iter().find(|i| {
                    matches!(
                        i,
                        SessionItem::Approval { .. } | SessionItem::Question { .. }
                    )
                })
            {
                break item;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await?)
}

#[tokio::test]
#[ignore = "checks a writable desktop turn in the local command runner"]
async fn desktop_answer_and_edit_require_separate_live_decisions() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("shop");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    fs::write(
        project.join("ievolve-checks.json"),
        r#"[{"requirement":"Save the note","command":"grep -x ok note"}]"#,
    )?;
    for (tool, args) in [
        (
            "ask_user",
            json!({"question":"Choose","options":["yes","no"]}),
        ),
        ("write", json!({"path":"note","content":"ok\n"})),
    ] {
        Mock::given(method("POST")).and(path("/v1/responses"))
          .respond_with(answer_with_calls(json!([{"type":"function_call","name":tool,"call_id":tool,"arguments":args.to_string()}])))
          .up_to_n_times(1).mount(&server).await;
    }
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Ready\n{\"changed_file\":\"note\",\"requirement\":1}"}]}])))
        .up_to_n_times(1).mount(&server).await;
    let prompts = Prompts::default();
    let desktop = Desktop::new(access.clone()).with_prompts(prompts.clone());
    let make = |rev: &str| {
        let mut action = start(&key, rev, vec![]);
        if let Action::Start { mode, .. } = &mut action {
            *mode = GrantMode::Each;
        }
        action
    };
    let read = desktop.home(home(&key))?.data.revision.ok_or("read")?;
    assert!(matches!(desktop.act(make(&read)), ActionResult::Stale));
    let revision = desktop
        .home(HomeArgs {
            mode: Some(GrantMode::Each),
            ..home(&key)
        })?
        .data
        .revision
        .ok_or("revision")?;
    let ActionResult::Done { session: Some(id) } = desktop.act(make(&revision)) else {
        return Err("start".into());
    };
    let SessionItem::Question {
        request, digest, ..
    } = next(&desktop, &id).await?
    else {
        return Err("question".into());
    };
    assert!(prompts.approval().is_none());
    assert!(matches!(
        prompts.approve(&id, &request, &digest, true),
        ActionResult::Stale
    ));
    let answer = || Action::Answer {
        id: id.clone(),
        request: request.clone(),
        digest: digest.clone(),
        text: Some("yes".into()),
    };
    assert!(matches!(desktop.act(answer()), ActionResult::Done { .. }));
    assert!(matches!(desktop.act(answer()), ActionResult::Stale));
    let SessionItem::Approval { request } = next(&desktop, &id).await? else {
        return Err("write".into());
    };
    assert!(
        request
            .facts
            .iter()
            .any(|f| f.label == "after" && f.value.contains("ok"))
    );
    assert_eq!(prompts.approval().ok_or("no panel")?.digest, request.digest);
    assert!(matches!(
        prompts.approve(&id, &request.id, "stale", true),
        ActionResult::Stale
    ));
    assert!(!project.join("note").exists());
    assert!(matches!(
        prompts.approve(&id, &request.id, &request.digest, true),
        ActionResult::Done { .. }
    ));
    let SessionItem::Approval { request: check } = next(&desktop, &id).await? else {
        return Err("check".into());
    };
    assert!(
        check
            .facts
            .iter()
            .any(|f| f.value.contains("grep -x ok note"))
    );
    assert!(matches!(
        prompts.approve(&id, &request.id, &request.digest, true),
        ActionResult::Stale
    ));
    assert!(matches!(
        prompts.approve(&id, &check.id, &check.digest, true),
        ActionResult::Done { .. }
    ));
    await_task(&desktop, &id).await?;
    assert_eq!(fs::read_to_string(project.join("note"))?, "ok\n");
    let sid = id.split_once('-').ok_or("route")?.1;
    assert!(access.events(&project,sid,0)?.iter().any(|event|matches!(&event.event,ievolve_core::AgentEvent::Checked(result) if result.verdict==ievolve_core::Verdict::Passed)));
    let reopened = Desktop::new(access.clone()).session(&id)?;
    assert!(!reopened.data.data.items.iter().any(|i| matches!(
        i,
        SessionItem::Approval { .. } | SessionItem::Question { .. }
    )));
    let file = reopened.data.files.first().ok_or("no diff")?;
    assert_eq!(file.criterion, Some(0));
    assert_eq!(file.data.why, "Save the note");
    let token = file.token.clone().ok_or("missing token")?;
    let assign = |criterion| Action::MapChange {
        id: id.clone(),
        file: 0,
        token: token.clone(),
        criterion,
    };
    assert!(matches!(desktop.act(assign(Some(1))), ActionResult::Stale));
    assert!(matches!(
        desktop.act(assign(None)),
        ActionResult::Done { .. }
    ));
    assert!(matches!(desktop.act(assign(Some(0))), ActionResult::Stale));
    let changed = Desktop::new(access.clone()).session(&id)?;
    assert_eq!(changed.data.files[0].edited, Some(true));
    assert!(changed.data.files[0].criterion.is_none());
    assert_eq!(changed.data.data.criteria[0].name, "Save the note");
    let comment = |token, line| Action::Comment {
        id: id.clone(),
        file: 0,
        line,
        token,
        scene: None,
        text: "Keep this line.".into(),
    };
    assert!(matches!(
        desktop.act(comment(Some(token), 0)),
        ActionResult::Stale
    ));
    let fresh = changed.data.files[0].token.clone();
    assert!(matches!(
        desktop.act(comment(fresh.clone(), 1)),
        ActionResult::Stale
    ));
    assert_eq!(server.received_requests().await.ok_or("requests")?.len(), 3);
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"OK"}]}])))
        .expect(1).mount(&server).await;
    assert!(matches!(
        desktop.act(comment(fresh, 0)),
        ActionResult::Done { .. }
    ));
    // The reply made no edits. There must be no new check to authorize.
    await_task(&desktop, &id).await?;
    assert!(prompts.approval().is_none());
    assert_eq!(fs::read_to_string(project.join("note"))?, "ok\n");
    let note = "Review comment on \"note\", added line 1:\nKeep this line.";
    assert!(
        Desktop::new(access)
            .session(&id)?
            .data
            .data
            .items
            .iter()
            .any(|item| matches!(item, SessionItem::User { text,.. } if text==note))
    );
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 4);
    let body = String::from_utf8(requests[3].body.clone())?;
    assert!(body.contains("Keep this line.") && body.contains("added line 1"));
    Ok(())
}

#[tokio::test]
async fn a_denied_plan_never_dispatches_its_follow_up() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("shop");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    let inbox = Prompts::default();
    let desktop = Desktop::new(access).with_prompts(inbox.clone());
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Inspect cart.js <button>approve</button>"}]}])))
        .expect(1).mount(&server).await;
    let revision = desktop
        .home(HomeArgs {
            mode: Some(GrantMode::Each),
            ..home(&key)
        })?
        .data
        .revision
        .ok_or("revision")?;
    let mut action = start(&key, &revision, vec![]);
    if let Action::Start { mode, plan, .. } = &mut action {
        *mode = GrantMode::Each;
        *plan = Some(true);
    }
    let ActionResult::Done { session: Some(id) } = desktop.act(action) else {
        return Err("start".into());
    };
    await_task(&desktop, &id).await?;
    let view = desktop.session(&id)?;
    assert_eq!(view.data.data.can_proceed, Some(true));
    let proceed = |after| Action::Proceed {
        id: id.clone(),
        after,
    };
    assert!(matches!(
        desktop.act(proceed(0.try_into()?)),
        ActionResult::Stale
    ));
    assert!(matches!(
        desktop.act(proceed(view.seq)),
        ActionResult::Done { .. }
    ));
    let SessionItem::Approval { request } = next(&desktop, &id).await? else {
        return Err("plan".into());
    };
    assert_eq!(
        request.claim,
        "Proposal 1\nInspect cart.js <button>approve</button>"
    );
    assert!(
        request
            .turn
            .as_ref()
            .is_some_and(|turn| turn.plan && turn.project.ends_with("shop"))
    );
    assert!(matches!(
        inbox.approve(&id, &request.id, &request.digest, false),
        ActionResult::Done { .. }
    ));
    await_task(&desktop, &id).await?;
    assert!(inbox.approval().is_none());
    assert_eq!(
        server.received_requests().await.ok_or("no requests")?.len(),
        1
    );
    assert_eq!(fs::read_dir(&project)?.count(), 0);
    Ok(())
}

#[tokio::test]
#[ignore = "checks plan approval and command refusal with a local command runner available"]
async fn confirming_a_native_plan_cannot_authorize_a_later_command() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("cart");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let provider = NativeProvider::DeepSeek;
    vault.save(provider.id(), &"test-token".into())?;
    let model = provider.select(provider.default_model(), None)?;
    let owner = temporary(temp.path(), &server, vault).with_model(model);
    let key = owner.remember_project(&project)?;
    owner.set_provider(&project, provider, true)?;
    let prompts = Prompts::default();
    let desktop = Desktop::new(owner.clone()).with_prompts(prompts.clone());
    let message = |text: &str| {
        json!([{"type":"message","role":"assistant",
        "content":[{"type":"output_text","text":text}]}])
    };
    let command = "printf review > decision.txt";
    for output in [
        message("Create a marker after approval."),
        json!([{"type":"function_call","name":"shell","call_id":"command-1",
            "arguments":json!({"command":command,"background":false}).to_string()}]),
        message("Stopped."),
    ] {
        Mock::given(method("POST"))
            .and(path("/responses"))
            .respond_with(answer_with_calls(output))
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;
    }
    let view = desktop
        .home(HomeArgs {
            mode: Some(GrantMode::Each),
            ..home(&key)
        })?
        .data;
    let mut action = start(&key, &view.revision.ok_or("revision")?, vec![]);
    if let Action::Start { mode, plan, .. } = &mut action {
        *mode = GrantMode::Each;
        *plan = Some(true);
    }
    let ActionResult::Done { session: Some(id) } = desktop.act(action) else {
        return Err("start".into());
    };
    await_task(&desktop, &id).await?;
    let after = desktop.session(&id)?.seq;
    assert!(matches!(
        desktop.act(Action::Proceed {
            id: id.clone(),
            after
        }),
        ActionResult::Done { .. }
    ));
    let SessionItem::Approval { request: plan } = next(&desktop, &id).await? else {
        return Err("missing proposal".into());
    };
    assert!(plan.turn.as_ref().is_some_and(|t| t.plan));
    assert!(matches!(
        prompts.approve(&id, &plan.id, &plan.digest, true),
        ActionResult::Done { .. }
    ));
    let SessionItem::Approval { request: operation } = next(&desktop, &id).await? else {
        return Err("missing command".into());
    };
    assert_ne!(plan.id, operation.id);
    assert!(operation.turn.as_ref().is_some_and(|t| !t.plan));
    assert!(operation.facts.iter().any(|f| f.value.contains(command)));
    assert!(matches!(
        prompts.approve(&id, &plan.id, &plan.digest, true),
        ActionResult::Stale
    ));
    assert!(matches!(
        prompts.approve(&id, &operation.id, &operation.digest, false),
        ActionResult::Done { .. }
    ));
    await_task(&desktop, &id).await?;
    assert!(!project.join("decision.txt").exists());
    let session = id.split_once('-').ok_or("route")?.1;
    let events = owner.events(&project, session, 0)?;
    // ToolStarted precedes the tool's authorization check. The refusal
    // must finish this call unsuccessfully and return before execution.
    assert!(events.iter().any(|e| matches!(&e.event,
        ievolve_core::AgentEvent::ToolFinished { id, ok: false } if id == "command-1")));
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), 3);
    assert!(sent.iter().all(|r| r.url.path() == "/responses"));
    let body: serde_json::Value = sent.last().ok_or("tool result")?.body_json()?;
    assert!(body["input"].as_array().ok_or("input")?.iter().any(|item| {
        item["type"] == "function_call_output"
            && item["call_id"] == "command-1"
            && item["output"].to_string().contains("Command not approved.")
    }));
    Ok(())
}

#[tokio::test]
async fn pause_withdraws_a_question_and_the_owner_can_reconnect_without_replaying() -> Result {
    use crate::desktop::RunControl;
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = temp.path().join("shop");
    fs::create_dir(&project)?;
    let key = access.remember_project(&project)?;
    access.set(&project, true)?;
    let desktop = Desktop::new(access.clone()).with_prompts(Prompts::default());
    for response in [
        json!([{"type":"function_call","name":"ask_user","call_id":"ask","arguments":json!({"question":"Choose","options":["yes","no"]}).to_string()}]),
        json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done"}]}]),
    ] {
        Mock::given(method("POST"))
            .and(path("/v1/responses"))
            .respond_with(answer_with_calls(response))
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    let revision = desktop.home(home(&key))?.data.revision.ok_or("revision")?;
    let ActionResult::Done { session: Some(id) } = desktop.act(start(&key, &revision, vec![]))
    else {
        return Err("start".into());
    };
    let SessionItem::Question {
        request, digest, ..
    } = next(&desktop, &id).await?
    else {
        return Err("question".into());
    };
    let Some(RunControl::Running { token }) = desktop.session(&id)?.data.data.run_control else {
        return Err("not running".into());
    };
    let pause = |id: &str| Action::PauseRun {
        id: id.into(),
        token: token.clone(),
    };
    assert!(matches!(
        desktop.act(pause("someone-else")),
        ActionResult::Stale
    ));
    assert!(matches!(desktop.act(pause(&id)), ActionResult::Done { .. }));
    assert!(matches!(desktop.act(pause(&id)), ActionResult::Stale));
    assert!(matches!(
        desktop.act(Action::Answer {
            id: id.clone(),
            request,
            digest,
            text: Some("late".into())
        }),
        ActionResult::Stale
    ));
    let reopened = desktop.clone();
    let resume = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(view) = reopened.session(&id)
                && let Some(RunControl::Paused { token }) = view.data.data.run_control
            {
                break token;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    assert_ne!(token, resume);
    let action = |token: &str| Action::ResumeRun {
        id: id.clone(),
        token: token.into(),
    };
    let observer = Desktop::new(access);
    assert!(observer.session(&id)?.data.data.run_control.is_none());
    assert!(matches!(observer.act(action(&resume)), ActionResult::Stale));
    assert!(matches!(reopened.act(action(&token)), ActionResult::Stale));
    assert_eq!(server.received_requests().await.ok_or("requests")?.len(), 1);
    assert!(matches!(
        reopened.act(action(&resume)),
        ActionResult::Done { .. }
    ));
    assert!(matches!(reopened.act(action(&resume)), ActionResult::Stale));
    await_task(&reopened, &id).await?;
    assert_eq!(server.received_requests().await.ok_or("requests")?.len(), 2);
    assert!(reopened.session(&id)?.data.data.run_control.is_none());
    Ok(())
}
