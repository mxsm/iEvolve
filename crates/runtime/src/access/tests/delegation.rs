mod background;
mod cancellation;
mod definitions;

use super::*;
use crate::DEFAULT_LIMITS;
use ievolve_core::AgentEvent;
use serde_json::{Value, json};

async fn reply(server: &MockServer, items: Value) {
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(answer_with_calls(items))
        .up_to_n_times(1)
        .mount(server)
        .await;
}

fn answer(text: &str) -> Value {
    json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]})
}

fn call(name: &str, id: &str, params: Value) -> Value {
    json!({"type":"function_call","name":name,"call_id":id,"arguments":params.to_string()})
}

#[tokio::test]
async fn child_has_an_inspectable_private_history_and_returns_only_the_conclusion() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    fs::write(project.join("cart.js"), "private-trace-only")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&project, true)?;
    access.memory_command(
        &project,
        "/remember Cart | test | payments | Protect payments",
    )?;
    reply(
        &server,
        json!([call("delegate", "a", json!({"task":"Inspect the cart"}))]),
    )
    .await;
    reply(
        &server,
        json!([
            answer("private-progress"),
            call("read", "b", json!({"path":"cart.js"}))
        ]),
    )
    .await;
    reply(&server, json!([answer("only-conclusion")])).await;
    reply(&server, json!([answer("finished")])).await;
    let mut events = Vec::new();
    access
        .run_session(
            &project,
            None,
            "payments parent-only",
            DEFAULT_LIMITS,
            None,
            |event| {
                events.push(event);
                Ok(())
            },
        )
        .await?;
    let child = events
        .iter()
        .find_map(|e| match e {
            AgentEvent::Notice(text) => text.strip_prefix("Read-only subagent "),
            _ => None,
        })
        .ok_or("missing child id")?;
    let parent = events
        .iter()
        .find_map(|event| match event {
            AgentEvent::Session { id } => Some(id),
            _ => None,
        })
        .ok_or("missing parent id")?;
    let recorded = access.events(&project, parent, 0)?;
    let timed = recorded
        .iter()
        .filter_map(|event| match &event.event {
            AgentEvent::Timing(t) => Some((event.sequence, t)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let (cursor, call) = timed
        .iter()
        .find(|(_, t)| {
            matches!(&t.work,
        ievolve_core::Work::Tool { child: Some(id), call: 1, .. } if id == child)
        })
        .ok_or("missing child span")?;
    assert_eq!(call.run, recorded[0].sequence);
    assert_eq!(call.turn, 1);
    let tail = access.events(&project, parent, *cursor)?;
    assert_eq!(tail, access.events(&project, parent, *cursor)?);
    assert!(tail.iter().all(|event| event.sequence > *cursor));
    assert!(
        access
            .events(&project, parent, recorded.last().ok_or("empty")?.sequence)?
            .is_empty()
    );
    assert_eq!(
        tail.iter()
            .filter(|event| matches!(&event.event, AgentEvent::Timing(t)
        if t.work == ievolve_core::Work::Run))
            .count(),
        1
    );
    let child_timing = access
        .events(&project, child, 0)?
        .into_iter()
        .filter_map(|e| match e.event {
            AgentEvent::Timing(t) => Some(t),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        child_timing
            .iter()
            .filter(|t| t.work == ievolve_core::Work::Model)
            .count(),
        2
    );
    assert!(child_timing.iter().any(|t| matches!(
        t.work,
        ievolve_core::Work::Tool {
            call: 1,
            child: None,
            ..
        }
    )));
    let rendered = serde_json::to_string(&(timed, child_timing))?;
    for hidden in [
        "Inspect the cart",
        "parent-only",
        "private-",
        "cart.js",
        "only-conclusion",
        FAKE,
    ] {
        assert!(!rendered.contains(hidden));
    }
    let trace = access.watch(&project, child)?;
    assert_eq!(trace.len(), 2);
    for body in &trace {
        let request: Value = serde_json::from_slice(body)?;
        let tools = request["tools"].as_array().ok_or("tools")?;
        assert_eq!(
            tools.iter().map(|t| t["name"].as_str()).collect::<Vec<_>>(),
            [
                Some("read"),
                Some("search"),
                Some("read_range"),
                Some("search_scope")
            ]
        );
        assert!(!request.to_string().contains("parent-only"));
    }
    assert!(String::from_utf8_lossy(&trace[1]).contains("private-trace-only"));
    assert!(
        !access
            .project_store(&project)?
            .loaded_memory(child)?
            .is_empty()
    );
    let sent = server.received_requests().await.ok_or("no requests")?;
    assert_eq!(sent.len(), 4);
    let final_request = std::str::from_utf8(&sent[3].body)?;
    assert!(final_request.contains("only-conclusion"));
    assert!(
        !final_request.contains("private-trace-only")
            && !final_request.contains("private-progress")
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, AgentEvent::Usage { .. }))
            .count(),
        4
    );
    Ok(())
}

#[tokio::test]
async fn child_cannot_delegate_even_when_the_model_requests_it() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&project, true)?;
    for id in ["outer", "inner"] {
        reply(
            &server,
            json!([call("delegate", id, json!({"task":"Recurse"}))]),
        )
        .await;
    }
    reply(&server, json!([answer("No result")])).await;
    access
        .run_session(&project, None, "Investigate", DEFAULT_LIMITS, None, |_| {
            Ok(())
        })
        .await?;
    let sent = server.received_requests().await.ok_or("no requests")?;
    assert_eq!(sent.len(), 3);
    assert!(std::str::from_utf8(&sent[2].body)?.contains("Subagent failed"));
    Ok(())
}

#[tokio::test]
async fn replay_the_cart_question_with_separate_parent_and_child_traces() -> Result {
    use ievolve_model::{Recording, openai::response_body};
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
    let mut trace = Recording::load(&base.join("replays/delegate.json"))?;
    let child = Recording::load(&base.join("replays/delegate-child.json"))?;
    assert_eq!(trace.turns.len(), 2);
    assert_eq!(child.turns.len(), 2);
    trace.turns.splice(1..1, child.turns);
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("cart");
    fs::create_dir(&project)?;
    fs::write(
        project.join("cart.js"),
        fs::read_to_string(base.join("fixtures/js-cart/cart.js"))?.replace("\r\n", "\n"),
    )?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let mut access = temporary(temp.path(), &server, vault).for_recording(&trace);
    access.bundled_skills = crate::skills::BUNDLED;
    access.set(&project, true)?;
    super::interface::replay_responses(&server, &trace).await;
    let mut response = String::new();
    let goal = "Use delegate exactly once. Ask a read-only subagent to read cart.js once and return only the exported function name. Do no other investigation. Reply with that name only.";
    access
        .run_session(&project, None, goal, DEFAULT_LIMITS, None, |event| {
            if let AgentEvent::Text(t) = event {
                response.push_str(&t)
            }
            Ok(())
        })
        .await?;
    assert_eq!(response, "totalCents");
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), trace.turns.len());
    for (i, (actual, turn)) in sent.iter().zip(&trace.turns).enumerate() {
        assert!(
            actual.body == response_body(&turn.request)?,
            "delegation request {i} changed"
        );
    }
    Ok(())
}
