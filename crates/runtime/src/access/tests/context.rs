use super::*;
use crate::{DEFAULT_LIMITS, PermissionMode, SessionOptions, Writes};
use ievolve_core::{AgentEvent, Check};
use ievolve_supervisor::Session;
use serde_json::{Value, json};

#[tokio::test]
async fn replay_manual_compaction_from_a_nested_terminal() -> Result {
    use ievolve_model::{Recording, openai::response_body};
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("example");
    fs::create_dir_all(root.join("spec"))?;
    for path in ["AGENTS.md", "spec/CLAUDE.md"] {
        let text = fs::read_to_string(base.join("fixtures/instructions").join(path))?;
        fs::write(root.join(path), text.replace("\r\n", "\n"))?;
    }
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let client = temporary(temp.path(), &server, vault).in_folder("spec".into());
    client.set(&root, true)?;
    let mut current: Option<String> = None;
    let mut expected = vec![];
    for (name, goal) in [
        (
            "instructions",
            "Without using tools, respond with the release name and the test label from the project instructions. Use exactly two words separated by a space.",
        ),
        (
            "compacted",
            "What were the same two words? Answer again using exactly those words, with no other text.",
        ),
    ] {
        let recording = Recording::load(&base.join(format!("replays/{name}.json")))?;
        let client = client.clone().for_recording(&recording);
        super::interface::replay_responses(&server, &recording).await;
        for turn in &recording.turns {
            expected.push(response_body(&turn.request)?);
        }
        if let Some(id) = &current {
            let summary = client.compact(&root, id, PermissionMode::ReadOnly)?;
            assert!(summary.contains("Cedar cobalt"));
        }
        let mut answer = String::new();
        let prior = current.clone();
        client
            .run_session(&root, prior.as_deref(), goal, DEFAULT_LIMITS, None, |e| {
                match e {
                    AgentEvent::Text(t) => answer.push_str(&t),
                    AgentEvent::Session { id } => current = Some(id),
                    _ => {}
                }
                Ok(())
            })
            .await?;
        assert_eq!(answer, "Cedar cobalt");
    }
    let actual = client.watch(&root, current.as_deref().ok_or("session")?)?;
    assert!(actual == expected);
    Ok(())
}

#[tokio::test]
async fn new_reply_can_trigger_a_boundary_before_the_next_receipt() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("repo");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let client = temporary(temp.path(), &server, vault.clone());
    client.set(&root, true)?;
    let large = format!(
        "{} PRIVATE_TRAILING_EVIDENCE",
        " old progress".repeat(17_000)
    );
    for text in [large.as_str(), "Continuing"] {
        Mock::given(method("POST")).and(path("/v1/responses"))
            .respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}])))
            .up_to_n_times(1)
            .mount(&server).await;
    }
    let mut session = None;
    let mut compacted = false;
    for goal in ["Fix the bug", "Continue"] {
        let id = session.clone();
        client
            .run_session(&root, id.as_deref(), goal, DEFAULT_LIMITS, None, |e| {
                match e {
                    AgentEvent::Session { id } => session = Some(id),
                    AgentEvent::Compacted { summary } => {
                        assert!(summary.contains("Fix the bug"));
                        compacted = true;
                    }
                    _ => {}
                }
                Ok(())
            })
            .await?;
    }
    assert!(compacted);
    let id = session.ok_or("session")?;
    let requests = client.watch(&root, &id)?;
    assert_eq!(requests.len(), 2);
    assert!(requests[1].len() < large.len() / 2);
    let state = client.consent.state_root(&root, false)?;
    let records = ievolve_store::Store::observe(&state, &*vault, &id)?;
    assert!(
        records
            .iter()
            .any(|bytes| String::from_utf8_lossy(bytes).contains(&large))
    );
    Ok(())
}

#[tokio::test]
async fn crossing_threshold_starts_a_visible_segment_and_retains_the_journal() -> Result {
    let temp = tempfile::tempdir()?;
    // A Windows temporary folder can use a short name such as RUNNER~1, while
    // the project root is always resolved. Compare paths in the same spelling.
    let project = temp.path().canonicalize()?.join("repo");
    let child = project.join("child");
    fs::create_dir_all(&child)?;
    fs::write(project.join("AGENTS.md"), format!("Root direction {FAKE}"))?;
    fs::write(project.join("CLAUDE.md"), "Do not load the fallback")?;
    fs::write(child.join("CLAUDE.md"), "Child direction")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let client = temporary(temp.path(), &server, vault.clone()).in_folder(child);
    client.set(&project, true)?;
    for (input, cached, answer) in [
        (200001, 100000, "old answer"),
        (5000, 1000, "second answer"),
        (6000, 4000, "third answer"),
    ] {
        let response = json!({"type":"response.completed","response":{"output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":answer}]}],"usage":{"input_tokens":input,"input_tokens_details":{"cached_tokens":cached},"output_tokens":15}}});
        Mock::given(method("POST"))
            .and(path("/v1/responses"))
            .respond_with(
                ResponseTemplate::new(200).set_body_string(format!("data: {response}\n\n")),
            )
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;
    }
    let mut events = vec![];
    client
        .run(
            &project,
            "Fix all empty carts.",
            SessionOptions {
                id: None,
                limits: DEFAULT_LIMITS,
                record: None,
                mode: PermissionMode::Ask,
                writes: Writes::Project {
                    denied: vec!["deploy".into()],
                },
                checks: vec![Check {
                    requirement: "Do not break tests".into(),
                    command: "npm test".into(),
                }],
                remove_checks: vec![],
                plan: false,
                approve_plan: false,
                user: None,
            },
            |e| {
                events.push(e);
                Ok(())
            },
        )
        .await?;
    let Some(AgentEvent::Session { id }) = events.first().cloned() else {
        return Err("session".into());
    };
    let initial = client.watch(&project, &id)?;
    let input = String::from_utf8(initial[0].clone())?;
    assert!(input.contains("Root direction") && input.contains("Child direction"));
    assert!(!input.contains(FAKE) && !input.contains("Do not load the fallback"));
    fs::write(project.join("AGENTS.md"), "Do not change the old prefix")?;
    for goal in ["Follow up", "Keep going"] {
        client
            .run_session(&project, Some(&id), goal, DEFAULT_LIMITS, None, |e| {
                events.push(e);
                Ok(())
            })
            .await?;
    }
    let summaries = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Compacted { summary } => Some(summary),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(summaries.len(), 1);
    let summary = summaries[0];
    for value in [
        "Fix all empty carts.",
        "Do not break tests",
        "npm test",
        "deploy",
        "ReadOnly",
        "Follow up",
    ] {
        assert!(summary.contains(value), "{value}");
    }
    let bodies = client.watch(&project, &id)?;
    assert_eq!(bodies[0], initial[0]);
    let requests = bodies
        .iter()
        .map(|bytes| serde_json::from_slice::<Value>(bytes))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let earlier = requests[1]["input"].as_array().ok_or("input")?;
    let later = requests[2]["input"].as_array().ok_or("input")?;
    assert!(later.starts_with(earlier));
    assert!(
        !requests[2]
            .to_string()
            .contains("Do not change the old prefix")
    );
    let totals = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Usage { tokens, .. } => Some(tokens.cached),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(totals, [100000, 1000, 4000]);
    client.set(&project, false)?;
    let before = vault.reads.load(Ordering::SeqCst);
    let summary = client.compact(&project, &id, PermissionMode::ReadOnly)?;
    assert!(summary.contains("Keep going"));
    assert_eq!(vault.reads.load(Ordering::SeqCst), before);
    assert_eq!(client.watch(&project, &id)?, bodies);
    let state = client.consent.state_root(&project, false)?;
    let session = Session::open(&state, &*vault, Some(&id))?;
    assert_eq!(session.checks()[0].command, "npm test");
    assert!(!session.refusals().is_empty());
    assert_eq!(server.received_requests().await.ok_or("log")?.len(), 3);
    Ok(())
}
