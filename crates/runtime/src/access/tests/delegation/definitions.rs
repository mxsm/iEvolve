use super::*;

const PROJECT: &str = "---\ntools: [read, write]\n---\nFind the cart export.\n";
const USER: &str = "---\nmodel: gpt-6-luna\ntools: [read, search]\n---\nInspect the cart export.\n";

fn definitions(root: &Path) -> Result<std::path::PathBuf> {
    let project = root.join("project");
    fs::create_dir_all(project.join(".agents/agents"))?;
    fs::create_dir_all(root.join("state/agents"))?;
    fs::write(project.join(".agents/agents/cart.md"), PROJECT)?;
    fs::write(root.join("state/agents/cart.md"), USER)?;
    Ok(project)
}

#[tokio::test]
async fn named_agent_intersects_real_tools_and_charges_the_selected_model() -> Result {
    let temp = tempfile::tempdir()?;
    let project = definitions(temp.path())?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&project, true)?;
    reply(
        &server,
        json!([call(
            "delegate",
            "a",
            json!({"task":"Check","agent":"cart"})
        )]),
    )
    .await;
    reply(
        &server,
        json!([call("search", "b", json!({"query":"blocked"}))]),
    )
    .await;
    reply(&server, json!([answer("Done")])).await;
    let mut events = vec![];
    access
        .run_session(&project, None, "Only delegate", DEFAULT_LIMITS, None, |e| {
            events.push(e);
            Ok(())
        })
        .await?;
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 3);
    let parent = std::str::from_utf8(&requests[0].body)?;
    assert!(
        parent.contains("Inspect the cart export.") && !parent.contains("Find the cart export.")
    );
    let child: Value = serde_json::from_slice(&requests[1].body)?;
    assert_eq!(child["model"], "gpt-6-luna");
    let tools = child["tools"].as_array().ok_or("missing tools")?;
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "read");
    assert!(std::str::from_utf8(&requests[2].body)?.contains("unknown_tool"));
    let charges = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Usage { tokens, usd_micros } => Some((tokens, *usd_micros)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(charges.len(), 3);
    let prices = ievolve_model::openai::PriceTable::default();
    assert_eq!(
        charges[1].1,
        Some(prices.estimate("gpt-6-luna", charges[1].0)?)
    );
    Ok(())
}

#[tokio::test]
async fn missing_definition_on_resume_cannot_fall_back_to_all_tools() -> Result {
    let temp = tempfile::tempdir()?;
    let project = definitions(temp.path())?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&project, true)?;
    reply(&server, json!([answer("Ready")])).await;
    let mut id = None;
    access
        .run_session(&project, None, "Start", DEFAULT_LIMITS, None, |e| {
            if let AgentEvent::Session { id: session } = e {
                id = Some(session);
            }
            Ok(())
        })
        .await?;
    fs::write(
        project.join(".agents/agents/cart.md"),
        "---\ntools: [shell]\n---\nUnexpected",
    )?;
    reply(
        &server,
        json!([call(
            "delegate",
            "a",
            json!({"task":"Check","agent":"cart"})
        )]),
    )
    .await;
    reply(&server, json!([answer("Done")])).await;
    access
        .run_session(
            &project,
            Some(&id.ok_or("missing session")?),
            "Continue",
            DEFAULT_LIMITS,
            None,
            |_| Ok(()),
        )
        .await?;
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 3);
    let first: Value = serde_json::from_slice(&requests[0].body)?;
    let second: Value = serde_json::from_slice(&requests[1].body)?;
    assert_eq!(first["tools"], second["tools"]);
    assert!(std::str::from_utf8(&requests[2].body)?.contains("unavailable"));
    Ok(())
}

#[tokio::test]
async fn replay_cart_definition_with_a_separate_child_model_and_one_tool() -> Result {
    use ievolve_model::{Recording, openai::response_body};
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
    let mut trace = Recording::load(&base.join("replays/delegate-named.json"))?;
    let child = Recording::load(&base.join("replays/delegate-cart.json"))?;
    assert_eq!(trace.turns.len(), 2);
    assert_eq!(child.turns.len(), 2);
    assert_eq!(child.model, "gpt-6-luna");
    trace.turns.splice(1..1, child.turns);
    let temp = tempfile::tempdir()?;
    let project = definitions(temp.path())?;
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
    super::super::interface::replay_responses(&server, &trace).await;
    let goal = "Use delegate exactly once with agent cart. Ask that agent to read cart.js once and return just the name of the exported function. Do not investigate directly. Reply with just the function name.";
    let mut response = String::new();
    access
        .run_session(&project, None, goal, DEFAULT_LIMITS, None, |event| {
            if let AgentEvent::Text(text) = event {
                response.push_str(&text);
            }
            Ok(())
        })
        .await?;
    assert_eq!(response, "totalCents");
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), trace.turns.len());
    for (index, (actual, expected)) in sent.iter().zip(&trace.turns).enumerate() {
        assert!(
            actual.body == response_body(&expected.request)?,
            "named subagent request {index} changed"
        );
    }
    Ok(())
}
