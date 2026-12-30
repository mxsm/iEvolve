use super::*;
use crate::{changes::Files, recovery::recover};
use ievolve_core::{AgentEvent, RunError, ToolCall, ToolOutput};
use ievolve_supervisor::Session;
use serde_json::{json, value::to_raw_value};

struct Confirm;

#[tokio::test]
async fn replay_cli_interruption_between_edit_intent_and_approval() -> Result {
    use ievolve_core::ModelEvent;
    use ievolve_model::{Recording, openai::response_body};
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
    let recording = Recording::load(&base.join("replays/recovery.json"))?;
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("cart");
    fs::create_dir(&root)?;
    let original = fs::read_to_string(base.join("fixtures/js-cart/cart.js"))?.replace("\r\n", "\n");
    let after = original.replace("totalCents(cart)", "totalCents(cart = [])");
    fs::write(root.join("cart.js"), &original)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault.clone());
    access.set(&root, true)?;
    let state = access.consent.state_root(&root, true)?;
    let mut session = Session::open(&state, &*vault, None)?;
    let id = session.id().to_owned();
    let mut files = Files::open(&root, &state)?;
    files.start(&mut session, &crate::Writes::Disabled)?;
    let mut prior = recording.turns[0].request.clone();
    prior.items.truncate(6);
    session.sent(&prior, &response_body(&prior)?)?;
    session.file_started(
        &ToolCall {
            call_id: "pending".into(),
            name: "edit".into(),
            arguments: to_raw_value(&json!({"path":"cart.js"}))?,
        },
        Some(original.as_bytes()),
        after.as_bytes(),
    )?;
    drop(session);
    drop(files);
    for turn in &recording.turns {
        let items = turn
            .events
            .iter()
            .filter_map(|event| {
                if let ModelEvent::Item(item) = event {
                    Some(item.raw.get())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        let body = format!(
            r#"{{"type":"response.completed","response":{{"output":[{items}],"usage":{{"input_tokens":1200,"output_tokens":40}}}}}}"#
        );
        Mock::given(method("POST"))
            .and(path("/v1/responses"))
            .respond_with(ResponseTemplate::new(200).set_body_string(format!("data: {body}\n\n")))
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    let mut answer = String::new();
    access.run_session(&root,Some(&id),"Stop editing. From the recovery report, did the interrupted edit apply? Read cart.js to verify the actual parameter. Reply only as yes or no, then a space and the exact signature.",crate::DEFAULT_LIMITS,None,|e|{if let AgentEvent::Text(t)=e{answer.push_str(&t);}Ok(())}).await?;
    assert_eq!(answer, "no export function totalCents(cart)");
    assert_eq!(fs::read_to_string(root.join("cart.js"))?, original);
    let requests = server.received_requests().await.ok_or("missing log")?;
    assert_eq!(requests.len(), recording.turns.len());
    for (actual, turn) in requests.iter().zip(&recording.turns) {
        assert!(
            actual.body == response_body(&turn.request)?,
            "request mismatch"
        );
    }
    Ok(())
}
impl crate::User for Confirm {
    fn approve(
        &self,
        event: &AgentEvent,
        _: crate::Offer<'_>,
    ) -> std::result::Result<Option<crate::ApprovalReply>, RunError> {
        assert!(
            matches!(event,AgentEvent::ApprovalRequested{request,..} if request.contains("note"))
        );
        Ok(Some(crate::ApprovalReply::Once))
    }
}

#[tokio::test]
async fn interrupted_file_compares_both_versions_and_never_overwrites_a_third() -> Result {
    for actual in ["after", "before", "other"] {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        let state = temp.path().join("a".repeat(64));
        fs::create_dir(&root)?;
        fs::write(root.join("note"), "before")?;
        let vault = FakeStore::default();
        vault.save(NAME, &FAKE.into())?;
        let mut session = Session::open(&state, &vault, None)?;
        let files = Files::open(&root, &state)?;
        let before = files.workspace()?.snapshot()?.to_string();
        session.checkpoint(&before)?;
        let call = ToolCall {
            call_id: "edit-step".into(),
            name: "edit".into(),
            arguments: to_raw_value(
                &json!({"path":"note","old_string":"before","new_string":"after"}),
            )?,
        };
        session.file_started(&call, Some(b"before"), b"after")?;
        fs::write(root.join("note"), actual)?;
        let id = session.id().to_owned();
        drop(session);
        let mut session = Session::open(&state, &vault, Some(&id))?;
        let mut events = vec![];
        let result = recover(&root, &files, &mut session, &vault, None, &mut |_, e| {
            events.push(e);
            Ok(())
        })
        .await;
        if actual == "other" {
            assert_eq!(
                result.err().map(|e| e.code),
                Some("recovery_required".into())
            );
            assert!(session.pending_command().is_some());
            recover(
                &root,
                &files,
                &mut session,
                &vault,
                Some(&Confirm),
                &mut |_, _| Ok(()),
            )
            .await?;
            assert!(session.undo_target(1).is_err());
        } else {
            result?;
        }
        assert_eq!(fs::read_to_string(root.join("note"))?, actual);
        assert!(session.pending_command().is_none());
        assert_eq!(
            session.unreported().last().ok_or("outcome")?.1.ok,
            actual == "after"
        );
    }
    Ok(())
}

#[tokio::test]
async fn resuming_a_background_command_does_not_resend_until_user_reviews_the_changes() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    fs::write(root.join("note"), "before")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault.clone());
    access.set(&root, true)?;
    let state = access.consent.state_root(&root, true)?;
    let mut session = Session::open(&state, &*vault, None)?;
    // Simulate an interrupted command in a known native conversation.
    session.select_model(DEFAULT_MODEL, DEFAULT_EFFORT)?;
    let id = session.id().to_owned();
    let mut files = Files::open(&root, &state)?;
    files.start(&mut session, &crate::Writes::Disabled)?;
    session.command_started(&ToolCall {
        call_id: "job".into(),
        name: "shell".into(),
        arguments: to_raw_value(&json!({"command":"printf x >> note","background":true}))?,
    })?;
    fs::write(root.join("note"), "beforex")?;
    session.snapshot_taken(&files.workspace()?.snapshot()?.to_string())?;
    drop(session);
    drop(files);
    let mut events = vec![];
    assert!(
        access
            .run_session(
                &root,
                Some(&id),
                "continue",
                crate::DEFAULT_LIMITS,
                None,
                |e| {
                    events.push(e);
                    Ok(())
                }
            )
            .await
            .is_err()
    );
    assert!(events.iter().any(|e|matches!(e,AgentEvent::ApprovalRequested{request,..} if request.contains("Modified")&&request.contains("note"))));
    assert!(server.received_requests().await.ok_or("log")?.is_empty());
    let answer = json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Resumed."}]}]);
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(answer_with_calls(answer))
        .mount(&server)
        .await;
    access
        .run(
            &root,
            "continue",
            crate::SessionOptions {
                id: Some(&id),
                limits: crate::DEFAULT_LIMITS,
                record: None,
                mode: crate::PermissionMode::ReadOnly,
                plan: false,
                approve_plan: false,
                writes: crate::Writes::Disabled,
                user: Some(&Confirm),
                checks: vec![],
                remove_checks: vec![],
            },
            |_| Ok(()),
        )
        .await?;
    let requests = access.watch(&root, &id)?;
    assert_eq!(requests.len(), 1);
    let body = std::str::from_utf8(&requests[0])?;
    assert!(body.contains("no longer running") && body.contains("not repeated"));
    assert_eq!(fs::read_to_string(root.join("note"))?, "beforex");
    Ok(())
}

#[tokio::test]
async fn a_completed_launch_followed_by_an_exit_is_reported_without_its_dead_handle() -> Result {
    let temp = tempfile::tempdir()?;
    let vault = FakeStore::default();
    let mut session = Session::open(&temp.path().join("state"), &vault, None)?;
    session.command_started(&ToolCall {
        call_id: "start".into(),
        name: "shell".into(),
        arguments: to_raw_value(&json!({"command":"sleep 1","background":true}))?,
    })?;
    session.command_finished(
        "start",
        &ToolOutput {
            image: None,
            ok: true,
            output: r#"{"id":"dead-handle"}"#.into(),
        },
    )?;
    let guidance = crate::recovery::guidance(&session);
    assert!(guidance.contains("no longer running"));
    assert!(!guidance.contains("dead-handle"));
    Ok(())
}
