use super::*;
use crate::{Action, DEFAULT_LIMITS, PermissionMode, SessionOptions, Update, Writes};
use ievolve_core::AgentEvent;
use serde_json::json;

fn run(id: Option<&str>) -> Action<'_> {
    question(id, FAKE)
}

fn question<'a>(id: Option<&'a str>, goal: &'a str) -> Action<'a> {
    Action::Run {
        goal,
        options: SessionOptions {
            id,
            limits: DEFAULT_LIMITS,
            record: None,
            mode: PermissionMode::ReadOnly,
            writes: Writes::Disabled,
            checks: vec![],
            remove_checks: vec![],
            plan: false,
            approve_plan: false,
            user: None,
        },
    }
}

#[tokio::test]
async fn replay_example_to_the_controller_and_a_separate_reader() -> Result {
    replay_cart("interface","Read cart.js exactly once. Reply with only the literal JavaScript expression multiplied in the reducer, including the multiplication operator. Do not run commands.",PermissionMode::ReadOnly,"item.cents * item.quantity").await
}

#[tokio::test]
async fn replay_a_real_terminal_question() -> Result {
    replay_cart(
        "terminal",
        "Use read once on cart.js. Reply with only the exported function name.",
        PermissionMode::Ask,
        "totalCents",
    )
    .await
}

async fn replay_cart(name: &str, goal: &str, mode: PermissionMode, expected: &str) -> Result {
    use ievolve_model::{Recording, openai::response_body};
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
    let recording = Recording::load(&base.join(format!("replays/{name}.json")))?;
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("cart");
    fs::create_dir(&root)?;
    let original = fs::read_to_string(base.join("fixtures/js-cart/cart.js"))?.replace("\r\n", "\n");
    fs::write(root.join("cart.js"), original)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let writer = temporary(temp.path(), &server, vault.clone()).for_recording(&recording);
    let reader = temporary(temp.path(), &server, vault);
    writer.set(&root, true)?;
    replay_responses(&server, &recording).await;
    let mut updates = Vec::new();
    let mut action = question(None, goal);
    if let Action::Run { options, .. } = &mut action
        && mode == PermissionMode::Ask
    {
        options.mode = mode;
        options.writes = Writes::Project { denied: vec![] };
    }
    writer
        .act(&root, action, |u| {
            updates.push(u);
            Ok(())
        })
        .await?;
    let AgentEvent::Session { id } = &updates[0].event else {
        return Err("session".into());
    };
    assert_eq!(reader.events(&root, id, 2)?, updates[2..]);
    let text = updates
        .iter()
        .filter_map(|u| match &u.event {
            AgentEvent::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert_eq!(text, expected);
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), recording.turns.len());
    for (request, turn) in sent.iter().zip(&recording.turns) {
        assert!(request.body == response_body(&turn.request)?);
    }
    Ok(())
}

#[cfg(feature = "learning")]
#[tokio::test]
async fn without_packs_skips_tools_prompts_and_classification_for_one_task() -> Result {
    use crate::Control;
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    fs::write(project.join("cart.js"), "let total = 0;")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&project, true)?;
    let version = super::pins::fixture(&access, &project)?;
    super::pins::activate(&access, &project, &version)?;
    let content = json!([{"type":"output_text","text":"Done"}]);
    let message = json!({"type":"message","role":"assistant","content":content});
    Mock::given(method("POST"))
        .respond_with(answer_with_calls(json!([message])))
        .mount(&server)
        .await;

    let matched = "Review messages/order.proto";
    let mut id = None;
    let mut references = 0;
    for (n, (goal, enabled)) in [(matched, false), (matched, true), ("Review cart.js", false)]
        .into_iter()
        .enumerate()
    {
        let resume = id.clone();
        let task = question(resume.as_deref(), goal);
        let mut control = Control::default();
        if !enabled {
            control = control.without_packs();
        }
        access
            .act_controlled(&project, task, control, |update| {
                match update.event {
                    AgentEvent::Session { id: current } => id = Some(current),
                    AgentEvent::Question { .. } | AgentEvent::ApprovalRequested { .. } => {
                        panic!("unexpected prompt")
                    }
                    _ => {}
                }
                Ok(())
            })
            .await?;
        assert!(id.is_some());
        let requests = server.received_requests().await.ok_or("requests")?;
        assert_eq!(requests.len(), n + 1, "unexpected classification request");
        let data: serde_json::Value = serde_json::from_slice(&requests[n].body)?;
        let tools = data["tools"].as_array().ok_or("tools")?;
        assert_eq!(
            tools.iter().any(|tool| tool["name"] == "record_evidence"),
            enabled
        );
        // Do not resubmit previous developer references on an opted-out resume.
        let count = data["input"]
            .as_array()
            .ok_or("input")?
            .iter()
            .filter(|item| item.to_string().contains(&version.id))
            .count();
        assert_eq!(count > references, enabled);
        if !enabled {
            assert_eq!(count, 0);
        }
        references = count;
    }
    Ok(())
}

#[tokio::test]
async fn refusals_carry_localizable_fields_without_project_text() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let client = temporary(temp.path(), &server, vault.clone());
    let refusal = client
        .act(temp.path(), run(None), |_| Ok(()))
        .await
        .err()
        .ok_or("expected a refusal")?;
    assert_eq!(refusal.code, "project_consent_required");
    assert_eq!(refusal.details["provider"], "openai");
    assert_eq!(refusal.details["action"], "run");
    assert!(!serde_json::to_string(&refusal)?.contains(FAKE));
    assert_eq!(vault.reads.load(Ordering::SeqCst), 0);
    let refusal = client
        .act(
            temp.path(),
            Action::Undo {
                id: FAKE,
                message: 8,
            },
            |_| Ok(()),
        )
        .await
        .err()
        .ok_or("expected a refusal")?;
    assert_eq!(refusal.details["message"], "8");
    assert!(!serde_json::to_string(&refusal)?.contains(FAKE));
    Ok(())
}

#[tokio::test]
async fn json_lines_and_a_reconnecting_client_share_the_durable_stream() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let writer = temporary(temp.path(), &server, vault.clone());
    let reader = temporary(temp.path(), &server, vault);
    writer.set(&project, true)?;
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":format!("Answer {FAKE}")}]}])))
        .expect(2).mount(&server).await;
    let mut id = None;
    let mut cli = Vec::new();
    let mut client = Vec::new();
    for _ in 0..2 {
        let resume = id.clone();
        writer
            .act(&project, run(resume.as_deref()), |update| {
                if let AgentEvent::Session { id: sid } = &update.event {
                    id = Some(sid.clone());
                    let visible = reader.events(&project, sid, update.sequence - 1);
                    assert_eq!(visible.as_deref().ok(), Some(std::slice::from_ref(&update)));
                }
                cli.push(update);
                Ok(())
            })
            .await?;
        let session = id.as_deref().ok_or("missing session")?;
        let after = client.last().map_or(0, |u: &Update| u.sequence);
        client.extend(reader.events(&project, session, after)?);
        assert_eq!(client, cli);
    }
    let session = id.as_deref().ok_or("missing session")?;
    writer.set(&project, false)?;
    let mut following = reader.follow(&project, session, 1);
    for expected in &cli[1..] {
        assert_eq!(following.next().await?, *expected);
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(40), following.next())
            .await
            .is_err()
    );
    for after in 0..=cli.len() {
        assert_eq!(
            reader.events(&project, session, after as u64)?,
            cli[after..]
        );
    }
    let failure = reader
        .events(&project, session, u64::MAX)
        .err()
        .ok_or("expected a refusal")?;
    assert_eq!(failure.code, "invalid_cursor");
    assert_eq!(failure.details["after"], u64::MAX.to_string());
    let mut lines = String::new();
    for (i, update) in cli.iter().enumerate() {
        assert_eq!(update.sequence, i as u64 + 1);
        lines.push_str(&serde_json::to_string(&update.event)?);
        lines.push('\n');
    }
    assert!(!lines.contains(FAKE));
    assert!(lines.contains("[REDACTED]"));
    let events = lines
        .lines()
        .map(serde_json::from_str)
        .collect::<serde_json::Result<Vec<AgentEvent>>>()?;
    assert_eq!(
        events,
        client.into_iter().map(|u| u.event).collect::<Vec<_>>()
    );
    Ok(())
}

pub(crate) async fn replay_responses(server: &MockServer, recording: &ievolve_model::Recording) {
    for turn in &recording.turns {
        let items = turn
            .events
            .iter()
            .filter_map(|e| match e {
                ievolve_core::ModelEvent::Item(i) => Some(i.raw.get()),
                _ => None,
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
            .mount(server)
            .await;
    }
}
