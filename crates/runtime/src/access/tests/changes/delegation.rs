use super::*;

fn assign(id: &str, goal: &str) -> Value {
    call(id, "delegate_edit", json!({"task":goal}))
}

#[tokio::test]
#[ignore = "local command runner for the parent's write approval"]
async fn approval_interruption_does_not_claim_an_independent_matching_edit() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    fs::write(root.join("code"), "before")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault.clone());
    access.set(&root, true)?;
    mock(&server, json!([assign("draft", "edit")])).await;
    mock(&server, json!([call("r", "read", json!({"path":"code"}))])).await;
    mock(
        &server,
        json!([call("w", "write", json!({"path":"code","content":"after"}))]),
    )
    .await;
    complete(&server).await;
    let mut id = None;
    let mut prompted = false;
    let mut task = options();
    task.mode = PermissionMode::Ask;
    let result = access
        .run(&root, "edit", task, |event| {
            match event {
                AgentEvent::Session { id: session } => id = Some(session),
                AgentEvent::ApprovalRequested { .. } => {
                    prompted = true;
                    return Err(ievolve_core::RunError {
                        code: "interrupted".into(),
                    });
                }
                _ => {}
            }
            Ok(())
        })
        .await;
    assert!(prompted && result.is_err());
    assert_eq!(fs::read(root.join("code"))?, b"before");
    fs::write(root.join("code"), "after")?;
    let state = access.consent.state_root(&root, false)?;
    let session = ievolve_supervisor::Session::open(&state, &*vault, Some(&id.ok_or("session")?))?;
    assert!(session.pending_proposal().is_none());
    assert!(session.unverified_proposal_paths().is_empty());
    Ok(())
}

#[tokio::test]
#[ignore = "local command runner for project edits and independent verification"]
async fn one_child_publishes_the_other_conflicts_and_the_parent_checks_and_undoes() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir_all(root.join("deploy"))?;
    fs::write(root.join("deploy/code"), "no")?;
    fs::write(root.join("code"), "before")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    mock(
        &server,
        json!([
            assign("first", "one"),
            assign("second", "two"),
            assign("third", "three")
        ]),
    )
    .await;
    for (path, new) in [
        ("code", "first"),
        ("code", "second"),
        ("deploy/code", "third"),
    ] {
        mock(&server, json!([call("r", "read", json!({"path":path}))])).await;
        mock(
            &server,
            json!([call("w", "write", json!({"path":path,"content":new}))]),
        )
        .await;
        complete(&server).await;
    }
    complete(&server).await;
    let mut events = vec![];
    let mut task = options();
    task.checks[0].command = "grep -qx first code && grep -qx no deploy/code".into();
    access
        .run(&root, "delegate edits", task, |e| {
            events.push(e);
            Ok(())
        })
        .await?;
    assert_eq!(fs::read(root.join("code"))?, b"first");
    assert_eq!(fs::read(root.join("deploy/code"))?, b"no");
    let sent = server.received_requests().await.ok_or("requests")?;
    let parent = std::str::from_utf8(&sent.last().ok_or("final")?.body)?;
    assert!(parent.contains("conflict") && parent.contains("refused"));
    assert!(events.iter().any(
        |e| matches!(e, AgentEvent::Checked(c) if c.verdict == ievolve_core::Verdict::Passed)
    ));
    let AgentEvent::Session { id } = &events[0] else {
        return Err("missing session".into());
    };
    access.undo(&root, id, 1)?;
    assert_eq!(fs::read(root.join("code"))?, b"before");
    Ok(())
}

#[tokio::test]
async fn read_only_delegation_cannot_request_an_edit_even_with_a_forged_tool_call() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    mock(&server, json!([assign("first", "forbidden")])).await;
    complete(&server).await;
    access
        .run_session(
            &root,
            None,
            "read only",
            crate::DEFAULT_LIMITS,
            None,
            |_| Ok(()),
        )
        .await?;
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), 2);
    assert!(std::str::from_utf8(&sent[1].body)?.contains("disabled"));
    Ok(())
}

#[tokio::test]
#[ignore = "replay the recorded edit offline and run the parent check in the local command runner"]
async fn replay_delegated_cart_edit_and_verify_then_undo() -> Result {
    use ievolve_model::{Recording, openai::response_body};
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
    let mut trace = Recording::load(&base.join("replays/delegate-edit.json"))?;
    let child = Recording::load(&base.join("replays/delegate-editor.json"))?;
    assert_eq!(trace.turns.len(), 2);
    trace.turns.splice(1..1, child.turns);
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("cart");
    fs::create_dir(&project)?;
    let original = fs::read_to_string(base.join("fixtures/js-cart/cart.js"))?.replace("\r\n", "\n");
    fs::write(project.join("cart.js"), &original)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let mut access = temporary(temp.path(), &server, vault).for_recording(&trace);
    access.bundled_skills = crate::skills::BUNDLED;
    access.set(&project, true)?;
    super::super::interface::replay_responses(&server, &trace).await;
    let mut events = vec![];
    let mut task = options();
    task.writes = Writes::Project { denied: vec![] };
    task.checks = vec![ievolve_core::Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "Default cart".into(),
        command: "grep -F 'totalCents(cart = [])' cart.js".into(),
    }];
    let goal = "Use delegate_edit exactly once. Ask the child to read cart.js and use edit once to replace totalCents(cart) with totalCents(cart = []). Do not edit directly or use other tools. After the result, reply with just the new function signature if applied.";
    access
        .run(&project, goal, task, |e| {
            events.push(e);
            Ok(())
        })
        .await?;
    assert!(matches!(
        events.last(),
        Some(AgentEvent::Summary {
            verdict: ievolve_core::Verdict::Passed,
            ..
        })
    ));
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), trace.turns.len());
    for (i, (actual, turn)) in sent.iter().zip(&trace.turns).enumerate() {
        assert!(
            actual.body == response_body(&turn.request)?,
            "delegated edit request {i} changed"
        );
    }
    assert_eq!(
        fs::read_to_string(project.join("cart.js"))?,
        original.replace("totalCents(cart)", "totalCents(cart = [])")
    );
    let AgentEvent::Session { id } = &events[0] else {
        return Err("missing session".into());
    };
    access.undo(&project, id, 1)?;
    assert_eq!(fs::read_to_string(project.join("cart.js"))?, original);
    Ok(())
}
