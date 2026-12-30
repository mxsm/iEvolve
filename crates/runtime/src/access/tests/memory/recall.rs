use super::*;
use ievolve_core::{AgentEvent, RunError};
use serde_json::{Value, json};

pub(super) async fn reply(server: &MockServer, items: Value) {
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(answer_with_calls(items))
        .up_to_n_times(1)
        .mount(server)
        .await;
}
pub(super) async fn done(server: &MockServer) {
    reply(server,json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Ready"}]}])).await;
}
pub(super) fn call(name: &str, id: &str, args: Value) -> Value {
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
                    AgentEvent::MemoryLoaded { entries, .. } => used.extend(entries),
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
        access
            .project_store(&project)?
            .loaded_memory(&session)?
            .len(),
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
async fn unrelated_work_loads_nothing_and_only_citations_count_as_use() -> Result {
    let temp = tempfile::tempdir()?;
    let p = temp.path().join("repo");
    fs::create_dir(&p)?;
    for (name, text) in [
        ("a", "the list of colors"),
        ("b", "the size"),
        ("c", "the name"),
    ] {
        fs::write(
            p.join(format!("{name}.txt")),
            format!("// {text} of the menu\n"),
        )?;
    }
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&p, true)?;
    for n in 1..=45 {
        access.memory_command(
            &p,
            &format!("/remember Billing{n} | invoices | invoice{n} | Round the invoice total {n} of each customer"),
        )?;
    }
    let read = |name: &str| call("read", name, json!({"path":format!("{name}.txt")}));
    reply(&server, json!([read("a"), read("b"), read("c")])).await;
    let text = "Round it [M45], [M44, M45]. Not [M1] or [M999] or [Main].";
    // The references are split across streamed pieces.
    let mut body = String::new();
    for piece in text.split_inclusive('4') {
        let delta = json!({"type":"response.output_text.delta","delta":piece});
        body.push_str(&format!("data: {delta}\n\n"));
    }
    let message = json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}]);
    let end = json!({"type":"response.completed","response":{"output":message,"usage":{"input_tokens":1200,"output_tokens":40}}});
    body.push_str(&format!("data: {end}\n\n"));
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    let (mut session, mut loaded, mut cited) = (String::new(), vec![], vec![]);
    access
        .run_session(
            &p,
            None,
            "What is in the menu files?",
            crate::DEFAULT_LIMITS,
            None,
            |event| {
                match event {
                    AgentEvent::Session { id } => session = id,
                    AgentEvent::MemoryLoaded { entries, .. } => loaded.push(entries),
                    AgentEvent::MemoryCited { entries, .. } => cited.push(entries),
                    _ => {}
                }
                Ok(())
            },
        )
        .await?;
    assert_eq!(loaded.iter().map(Vec::len).collect::<Vec<_>>(), [20]);
    assert!(loaded[0].contains(&45) && loaded[0].contains(&44) && !loaded[0].contains(&1));
    assert_eq!(cited, [[45, 44]]);
    let shown = access.memory_command(&p, &format!("/memory used {session}"))?;
    assert_eq!(shown.lines.len(), 1);
    let shown: Value = serde_json::from_str(&shown.lines[0])?;
    assert_eq!(shown["used"], json!([44, 45]));
    assert_eq!(shown["loaded"].as_array().map(Vec::len), Some(20));
    Ok(())
}

fn input(body: &[u8]) -> Result<Vec<Value>> {
    let body: Value = serde_json::from_slice(body)?;
    Ok(body["input"].as_array().ok_or("input")?.clone())
}

#[tokio::test]
async fn a_session_continues_with_the_corrected_entry() -> Result {
    let temp = tempfile::tempdir()?;
    let p = temp.path().join("repo");
    fs::create_dir(&p)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&p, true)?;
    access.memory_command(&p, "/remember Keep old readers working")?;
    access.memory_command(&p, "/remember Billing | cart | cents | Totals are cents")?;
    for _ in 0..6 {
        done(&server).await;
    }
    let run = async |session: Option<String>| -> Result<(String, Vec<i64>)> {
        let mut id = session.clone().unwrap_or_default();
        let mut loaded = vec![];
        access
            .run_session(
                &p,
                session.as_deref(),
                "Explain the menu",
                crate::DEFAULT_LIMITS,
                None,
                |event| {
                    match event {
                        AgentEvent::Session { id: new } => id = new,
                        AgentEvent::MemoryLoaded { entries, .. } => loaded.extend(entries),
                        _ => {}
                    }
                    Ok(())
                },
            )
            .await?;
        Ok((id, loaded))
    };
    let (session, _) = run(None).await?;
    access.memory_command(&p, "/memory correct 1 Keep old readers and writers working")?;
    access.memory_command(&p, "/remember Billing | cart | cents | Totals are euros")?;
    let (_, loaded) = run(Some(session.clone())).await?;
    // The conflict waits for the user, so only the correction is new.
    assert_eq!(loaded, [3]);
    access.memory_command(&p, "/memory confirm 4")?;
    assert_eq!(run(Some(session.clone())).await?.1, [4]);
    assert!(run(Some(session.clone())).await?.1.is_empty());

    let sent = server.received_requests().await.ok_or("requests")?;
    let turns = sent
        .iter()
        .map(|r| input(&r.body))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for pair in turns.windows(2) {
        // Earlier messages stay as they were, so the provider can cache them.
        assert_eq!(pair[1][..pair[0].len()], pair[0][..]);
    }
    let notes = |turn: &[Value]| {
        turn.iter()
            .filter_map(|m| m["content"].as_str())
            .filter(|s| s.contains("\"replaced\""))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert!(notes(&turns[0]).is_empty());
    let note = notes(&turns[1]).join("");
    assert!(note.contains(r#""replaced":[{"by":3,"id":1}]"#), "{note}");
    assert!(note.contains("readers and writers") && !note.contains("Totals"));
    assert!(notes(&turns[2])[1].contains("Totals are euros"));
    assert_eq!(notes(&turns[3]).len(), 2);

    // A summary leaves memory out. The next run loads what applies now.
    access.compact(&p, &session, crate::PermissionMode::ReadOnly)?;
    assert_eq!(run(Some(session.clone())).await?.1, [4, 3]);
    let sent = server.received_requests().await.ok_or("requests")?;
    let last = String::from_utf8_lossy(&sent[4].body).into_owned();
    assert_eq!(
        last.matches("Keep old readers and writers working").count(),
        1
    );
    assert_eq!(last.matches("Totals are euros").count(), 1);
    assert!(!last.contains("Totals are cents"));

    // Text that may no longer be sent still stops the session.
    access.memory_command(&p, "/memory local 3")?;
    let stopped = run(Some(session)).await.err().ok_or("sent local memory")?;
    assert!(stopped.to_string().contains("memory_scope_changed"));
    assert_eq!(server.received_requests().await.ok_or("requests")?.len(), 5);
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
    let tools =
        MemoryRun::open(&collector, &crate::Selection::default(), None, "test", None)?.tools()?;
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
    let next = temporary(temp.path(), &server, vault).for_recording(&recording);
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
    // The request says when the user confirmed the entry, which is today.
    let known = next.project_store(&cart)?.entries()?.remove(0).known;
    for (req, turn) in sent.iter().zip(&recording.turns) {
        let body = String::from_utf8(req.body.clone())?;
        let body = body.replace(&known, "confirmed by the user on 2026-12-26");
        assert!(body.as_bytes() == response_body(&turn.request)?);
    }
    next.set(&other, true)?;
    done(&server).await;
    next.run_session(&other, None, goal, crate::DEFAULT_LIMITS, None, |_| Ok(()))
        .await?;
    let sent = server.received_requests().await.ok_or("requests")?;
    assert!(!String::from_utf8_lossy(&sent.last().ok_or("other")?.body).contains("totalCents"));
    Ok(())
}
