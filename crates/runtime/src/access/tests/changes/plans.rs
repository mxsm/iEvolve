use super::*;
use ievolve_core::StepState;

fn step(id: &str, title: &str) -> Value {
    json!({"id":id,"title":title,"state":"reported","requirement_ids":[],"references":["docs/cli.md"]})
}

#[tokio::test]
async fn plan_status_exposes_identifiers_and_stale_updates_cannot_replace_a_proposal() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault.clone());
    access.set(&root, true)?;
    mock(
        &server,
        json!([
            call("status", "plan_status", json!({})),
            call(
                "first",
                "update_plan",
                json!({"revision":0,"steps":[step("","Read"),step("","Read")]})
            ),
            call(
                "stale",
                "update_plan",
                json!({"revision":0,"steps":[step("","Discard")]})
            ),
            call(
                "unknown",
                "update_plan",
                json!({"revision":1,"steps":[step("s1_7","Discard")]})
            ),
            call("downgrade", "update_plan", json!({"steps":["Discard"]})),
            call(
                "reorder",
                "update_plan",
                json!({"revision":1,"steps":[step("s1_2","Review"),step("s1_1","Read")]})
            ),
            call("now", "plan_status", json!({}))
        ]),
    )
    .await;
    complete(&server).await;
    let mut task = options();
    task.checks.clear();
    task.plan = true;
    task.writes = Writes::Disabled;
    let mut events = vec![];
    access
        .run(&root, "Plan research", task, |e| {
            events.push(e);
            Ok(())
        })
        .await?;
    let Some(AgentEvent::Session { id }) = events.first() else {
        return Err("missing session".into());
    };
    for call in [
        "status",
        "first",
        "stale",
        "unknown",
        "downgrade",
        "reorder",
        "now",
    ] {
        assert!(
            events.contains(&AgentEvent::ToolFinished {
                id: call.into(),
                ok: !matches!(call, "stale" | "unknown" | "downgrade")
            }),
            "{call}"
        );
    }
    let state = access.consent.state_root(&root, false)?;
    let s = ievolve_supervisor::Session::open(&state, &*vault, Some(id))?;
    let status = s.plan_status()?;
    assert_eq!(status.plan.revision, 2);
    assert_eq!(status.plan.steps[0].id, "s1_2");
    assert_eq!(status.plan.steps[0].state, StepState::Reported);
    assert!(status.evidence.is_none());
    let shown = s.proposal_display().ok_or("no proposal")?;
    assert!(shown.contains("Proposal 1") && shown.contains("Plan revision 2"));
    assert!(shown.contains("[s1_2] Review") && shown.contains("docs/cli.md"));
    assert!(!shown.contains("Discard"));
    let requests = server.received_requests().await.ok_or("no requests")?;
    let input: Value = serde_json::from_slice(&requests.last().ok_or("no reply")?.body)?;
    let text = input["input"]
        .as_array()
        .ok_or("missing input")?
        .iter()
        .find(|entry| entry["call_id"] == "now" && entry["type"] == "function_call_output")
        .and_then(|entry| entry["output"].as_str())
        .ok_or("missing status output")?;
    assert!(text.contains("s1_2") && text.contains("Review"));
    Ok(())
}
