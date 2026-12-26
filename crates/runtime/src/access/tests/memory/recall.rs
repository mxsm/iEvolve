use super::*;
use ievolve_core::{AgentEvent, RunError};
use serde_json::{Value, json};

async fn reply(server: &MockServer, items: Value) {
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(answer_with_calls(items))
        .up_to_n_times(1)
        .mount(server)
        .await;
}
async fn done(server: &MockServer) {
    reply(server,json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Ready"}]}])).await;
}
fn call(name: &str, id: &str, args: Value) -> Value {
    json!({"type":"function_call","call_id":id,"name":name,"arguments":args.to_string()})
}

#[tokio::test]
async fn recalled_after_restart_with_late_path_match_and_per_run_usage() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("cart");
    fs::create_dir(&project)?;
    fs::write(project.join("legacy.rs"), "fn read_v1() {}")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let first = temporary(temp.path(), &server, vault.clone());
    first.set(&project, true)?;
    first.memory_command(
        &project,
        "/remember Compatibility | parser | legacy.rs | old-wire-fixture",
    )?;
    first.memory_command(
        &project,
        "/remember HiddenTopic | secret | internal | never-emit-fixture",
    )?;
    first.memory_command(&project, "/memory local 2")?;
    for n in 0..22 {
        first.memory_command(
            &project,
            &format!("/remember Billing | cents | item{n} | charge for item{n}"),
        )?;
    }
    drop(first);
    let access = temporary(temp.path(), &server, vault);
    reply(
        &server,
        json!([call("read", "read1", json!({"path":"legacy.rs"}))]),
    )
    .await;
    reply(
        &server,
        json!([call("search", "search1", json!({"query":"legacy.rs"}))]),
    )
    .await;
    done(&server).await;
    let mut used = vec![];
    let mut session = String::new();
    access
        .run_session(
            &project,
            None,
            "Billing charge",
            crate::DEFAULT_LIMITS,
            None,
            |event| {
                match event {
                    AgentEvent::Session { id } => session = id,
                    AgentEvent::MemoryUsed { entries, .. } => used.extend(entries),
                    _ => {}
                }
                Ok(())
            },
        )
        .await?;
    let sent = server.received_requests().await.ok_or("wire")?;
    assert_eq!(sent.len(), 3);
    let bodies = sent
        .iter()
        .map(|r| String::from_utf8_lossy(&r.body))
        .collect::<Vec<_>>();
    assert!(bodies[0].contains("charge for item") && bodies[0].contains("Compatibility"));
    assert!(!bodies[0].contains("old-wire-fixture"));
    assert!(
        bodies
            .iter()
            .all(|s| !s.contains("never-emit-fixture") && !s.contains("HiddenTopic"))
    );
    assert_eq!(bodies[1].matches("old-wire-fixture").count(), 1);
    assert_eq!(bodies[2].matches("old-wire-fixture").count(), 1);
    assert!(used.contains(&1) && used.len() == 21);
    assert_eq!(
        access.project_store(&project)?.used_memory(&session)?.len(),
        21
    );
    access.memory_command(&project, "/memory local 1")?;
    let err = access
        .run_session(
            &project,
            Some(&session),
            "Continue",
            crate::DEFAULT_LIMITS,
            None,
            |_| Ok(()),
        )
        .await;
    assert!(matches!(err,Err(RunError{code}) if code=="memory_scope_changed"));
    assert_eq!(server.received_requests().await.ok_or("wire")?.len(), 3);
    assert!(
        access
            .fork(&project, &session, 1, &temp.path().join("fork"))
            .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn tools_read_confirmed_entries_and_cannot_promote_their_notes() -> Result {
    let temp = tempfile::tempdir()?;
    let p = temp.path().join("repo");
    fs::create_dir(&p)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&p, true)?;
    access.memory_command(&p, "/remember Protocol | parser | readV1 | keep reading v1")?;
    reply(
        &server,
        json!([
            call("memory_search", "s", json!({"query":"readV1"})),
            call("memory_read", "r", json!({"id":1})),
            call(
                "memory_note",
                "n",
                json!({"topic":"Protocol","scope":"parser","cues":["idea"],"text":"guess"})
            )
        ]),
    )
    .await;
    done(&server).await;
    access
        .run_session(
            &p,
            None,
            "Protocol",
            crate::DEFAULT_LIMITS,
            None,
            |_| Ok(()),
        )
        .await?;
    let log = server.received_requests().await.ok_or("log")?;
    let input = serde_json::from_slice::<Value>(&log[1].body)?;
    let outputs = input["input"]
        .as_array()
        .ok_or("input")?
        .iter()
        .filter_map(|v| v["output"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(outputs.len(), 3);
    assert!(outputs[..2].iter().all(|s| s.contains("keep reading v1")));
    let store = access.project_store(&p)?;
    let entries = store.entries()?;
    assert_eq!(entries[1].source, "model");
    assert_eq!(entries[1].status, "candidate");
    assert!(store.read_memory(2, Audience::Cloud)?.is_none());
    drop(store);
    access.memory_command(&p, "/memory off")?;
    done(&server).await;
    access
        .run_session(&p, None, "Follow up", crate::DEFAULT_LIMITS, None, |_| {
            Ok(())
        })
        .await?;
    let log = server.received_requests().await.ok_or("log")?;
    assert!(!String::from_utf8_lossy(&log[2].body).contains("keep reading v1"));
    Ok(())
}

#[tokio::test]
async fn disabled_tools_are_inert_and_notes_reject_a_claimed_source() -> Result {
    use crate::{evidence::Collector, memory::recall::MemoryRun};
    use ievolve_core::ToolCall;
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&project, true)?;
    access.memory_command(&project, "/memory on")?;
    let collector = Collector {
        access: &access,
        project: &project,
        session: "test".into(),
        key: FAKE.into(),
        user: None,
        sequence: 1.into(),
    };
    let tools = MemoryRun::open(&collector, &crate::Selection::default(), None, "test")?.tools()?;
    assert_eq!(tools.len(), 3);
    let draft = json!({"text":"guess","topic":"choice","cues":["keep"],"scope":"cart"});
    let mut forged = draft.clone();
    forged["source"] = json!("user");
    let invoke = |name: &str, args: &Value| -> Result<ToolCall> {
        Ok(ToolCall {
            call_id: "id".into(),
            name: name.into(),
            arguments: serde_json::value::to_raw_value(args)?,
        })
    };
    assert!(tools[2].effects(&invoke("memory_note", &forged)?).is_err());
    access.memory_command(&project, "/remember Keep cart")?;
    access.memory_command(&project, "/memory off")?;
    for (tool, args) in tools
        .iter()
        .zip([json!({"query":"Keep"}), json!({"id":1}), draft])
    {
        assert_eq!(
            tool.run(&invoke(&tool.spec().name, &args)?).await?.output,
            "[]"
        );
    }
    assert_eq!(access.project_store(&project)?.entries()?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn replay_confirmed_requirement_in_fresh_cart_and_isolate_other_project() -> Result {
    use ievolve_model::{Recording, openai::response_body};
    let recording = Recording::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/memory.json"),
    )?;
    let temp = tempfile::tempdir()?;
    let cart = temp.path().join("cart");
    let other = temp.path().join("other");
    fs::create_dir(&cart)?;
    fs::create_dir(&other)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let first = temporary(temp.path(), &server, vault.clone());
    first.set(&cart, true)?;
    first.memory_command(&cart,"/remember Compatibility | cart | totals | The identifier for cart totals must remain totalCents for old clients.")?;
    drop(first);
    let next = temporary(temp.path(), &server, vault);
    super::super::interface::replay_responses(&server, &recording).await;
    let goal = "According to the confirmed project requirement, which cart totals identifier must be kept for old clients? Reply with only the identifier. Do not use tools.";
    let mut answer = String::new();
    next.run_session(&cart, None, goal, crate::DEFAULT_LIMITS, None, |event| {
        if let AgentEvent::Text(text) = event {
            answer.push_str(&text);
        }
        Ok(())
    })
    .await?;
    assert_eq!(answer, "totalCents");
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), recording.turns.len());
    for (req, turn) in sent.iter().zip(&recording.turns) {
        assert!(req.body == response_body(&turn.request)?);
    }
    next.set(&other, true)?;
    done(&server).await;
    next.run_session(&other, None, goal, crate::DEFAULT_LIMITS, None, |_| Ok(()))
        .await?;
    let sent = server.received_requests().await.ok_or("requests")?;
    assert!(!String::from_utf8_lossy(&sent.last().ok_or("other")?.body).contains("totalCents"));
    Ok(())
}
