use super::*;
use ievolve_core::{ChildState, ChildTask};
use tokio::time::timeout;

fn output<'a>(body: &'a Value, id: &str) -> Option<&'a str> {
    body["input"]
        .as_array()?
        .iter()
        .find(|item| item["type"] == "function_call_output" && item["call_id"] == id)?["output"]
        .as_str()
}

fn result(body: &Value, id: &str) -> Value {
    output(body, id)
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default()
}

fn control(name: &str, id: &str, body: &Value, start: &str) -> Value {
    call(
        &format!("delegate_{name}"),
        id,
        json!({"handle":result(body,start)["handle"]}),
    )
}

fn parent(body: &Value) -> bool {
    body["tools"]
        .as_array()
        .is_some_and(|tools| tools.iter().any(|t| t["name"] == "delegate_start"))
}

fn response(items: Value) -> ResponseTemplate {
    answer_with_calls(items)
}

fn readers(request: &wiremock::Request) -> ResponseTemplate {
    let body = serde_json::from_slice(&request.body).unwrap_or_default();
    if !parent(&body) {
        if body.to_string().contains("slow research") {
            return response(json!([answer("late answer")])).set_delay(Duration::from_secs(60));
        }
        return response(json!([answer("only-conclusion")]));
    }
    if output(&body, "slow").is_none() {
        return response(json!([
            call("delegate_start", "slow", json!({"task":"slow research"})),
            call("delegate_start", "a", json!({"task":"topic A"})),
            call("delegate_start", "b", json!({"task":"topic B"})),
            call("delegate_start", "c", json!({"task":"topic C"})),
        ]));
    }
    if output(&body, "poll").is_none() {
        return response(json!([
            control("status", "poll", &body, "slow"),
            control("wait", "wa", &body, "a"),
            control("wait", "wb", &body, "b"),
            control("wait", "wc", &body, "c"),
        ]));
    }
    if output(&body, "stop").is_none() {
        return response(json!([
            control("wait", "race", &body, "slow"),
            control("cancel", "stop", &body, "slow"),
            control("wait", "repeat", &body, "a"),
            control("status", "after", &body, "c"),
        ]));
    }
    response(json!([answer("finished")]))
}

fn fixture(root: &Path, server: &MockServer) -> Result<CloudAccess> {
    let project = root.join("project");
    fs::create_dir(&project)?;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(root, server, vault);
    access.set(&project, true)?;
    Ok(access)
}

#[tokio::test]
async fn four_readers_overlap_with_the_parent_and_settle_only_once() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    let server = MockServer::start().await;
    let access = fixture(temp.path(), &server)?;
    Mock::given(method("POST"))
        .respond_with(readers)
        .mount(&server)
        .await;
    let mut events = vec![];
    timeout(
        Duration::from_secs(15),
        access.run_session(
            &project,
            None,
            "parent only",
            DEFAULT_LIMITS,
            None,
            |event| {
                events.push(event);
                Ok(())
            },
        ),
    )
    .await??;
    let requests = server.received_requests().await.ok_or("requests")?;
    let mut parents = vec![];
    for request in &requests {
        let body: Value = serde_json::from_slice(&request.body)?;
        if parent(&body) {
            parents.push(body);
        } else {
            assert!(!body.to_string().contains("parent only"));
            for tool in body["tools"].as_array().ok_or("child tools")? {
                assert!(matches!(
                    tool["name"].as_str(),
                    Some("read" | "search" | "read_range" | "search_scope")
                ));
            }
        }
    }
    assert_eq!(parents.len(), 4);
    let last = parents.last().ok_or("parent")?;
    assert_eq!(result(last, "poll")["state"], "running");
    for id in ["wa", "wb", "wc", "repeat"] {
        assert_eq!(result(last, id)["conclusion"], "only-conclusion");
        assert_eq!(result(last, id)["requests"], 1);
    }
    assert_eq!(result(last, "after")["state"], "completed");
    assert!(result(last, "after").get("conclusion").is_none());
    for id in ["race", "stop"] {
        assert_eq!(result(last, id)["state"], "cancelled");
        assert!(result(last, id).get("conclusion").is_none());
    }
    let jobs: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Child(info) => Some(info),
            _ => None,
        })
        .collect();
    assert_eq!(jobs.len(), 8);
    assert_eq!(
        jobs.iter()
            .filter(|j| j.state == ChildState::Completed)
            .count(),
        3
    );
    assert_eq!(
        jobs.iter()
            .filter(|j| j.state == ChildState::Cancelled)
            .count(),
        1
    );
    for start in jobs.iter().filter(|j| j.state == ChildState::Running) {
        assert_eq!(jobs.iter().filter(|j| j.child == start.child).count(), 2);
        assert!(!access.events(&project, &start.child, 0)?.is_empty());
    }
    let receipts = events
        .iter()
        .filter(|event| matches!(event, AgentEvent::Usage { .. }))
        .count();
    assert_eq!(receipts, 7);
    let Some(AgentEvent::Session { id }) = events.first() else {
        return Err("parent".into());
    };
    let replay = access.events(&project, id, 0)?;
    let cursor = replay
        .iter()
        .find(|u| matches!(u.event, AgentEvent::Child(_)))
        .ok_or("missing start")?
        .sequence;
    assert_eq!(
        access
            .events(&project, id, cursor)?
            .iter()
            .filter(|u| matches!(u.event, AgentEvent::Child(_)))
            .count(),
        7
    );
    Ok(())
}

#[tokio::test]
async fn a_completed_reader_is_checked_again_before_every_delivery() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    let server = MockServer::start().await;
    let access = fixture(temp.path(), &server)?;
    let file = project.join("code");
    fs::write(&file, "old")?;
    Mock::given(method("POST"))
        .respond_with(move |request: &wiremock::Request| {
            let body = serde_json::from_slice(&request.body).unwrap_or_default();
            if !parent(&body) {
                return response(json!([answer("old-conclusion")]));
            }
            if output(&body, "a").is_none() {
                return response(json!([call(
                    "delegate_start",
                    "a",
                    json!({"task":"investigate"})
                )]));
            }
            if output(&body, "ready").is_none() {
                return response(json!([control("wait", "ready", &body, "a")]));
            }
            if output(&body, "again").is_none() {
                if fs::write(&file, "different").is_err() {
                    return ResponseTemplate::new(400);
                }
                return response(json!([control("wait", "again", &body, "a")]));
            }
            response(json!([answer("done")]))
        })
        .mount(&server)
        .await;
    access
        .run_session(&project, None, "check file", DEFAULT_LIMITS, None, |_| {
            Ok(())
        })
        .await?;
    let requests = server.received_requests().await.ok_or("requests")?;
    let last: Value = serde_json::from_slice(&requests.last().ok_or("request")?.body)?;
    assert_eq!(result(&last, "ready")["conclusion"], "old-conclusion");
    assert_eq!(result(&last, "again")["state"], "stale");
    assert!(result(&last, "again").get("conclusion").is_none());
    Ok(())
}

#[tokio::test]
async fn an_interrupted_handle_is_never_a_session_or_project_lookup() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    let server = MockServer::start().await;
    let access = fixture(temp.path(), &server)?;
    let state = access.consent.state_root(&project, true)?;
    let mut journal = ievolve_supervisor::Session::open(&state, &*access.credentials, None)?;
    journal.select_model(DEFAULT_MODEL, DEFAULT_EFFORT)?;
    let id = journal.id().to_owned();
    let job = ChildTask {
        child: "ab".repeat(16),
        baseline: "f".repeat(40),
        state: ChildState::Running,
        requests: 0,
        tokens: Default::default(),
        usd_micros: 0,
    };
    journal.record_event(&AgentEvent::Session { id: id.clone() })?;
    journal.record_event(&AgentEvent::Child(job.clone()))?;
    drop(journal);
    let other = temp.path().join("other");
    fs::create_dir(&other)?;
    access.set(&other, true)?;
    for (root, target, interrupted) in [
        (&project, Some(id.as_str()), true),
        (&project, None, false),
        (&other, None, false),
    ] {
        reply(
            &server,
            json!([call("delegate_wait", "lost", json!({"handle":job.child}))]),
        )
        .await;
        reply(&server, json!([answer("done")])).await;
        let mut events = vec![];
        access
            .run_session(root, target, "recover", DEFAULT_LIMITS, None, |event| {
                events.push(event);
                Ok(())
            })
            .await?;
        assert_eq!(events.iter().any(|e|matches!(e,AgentEvent::Child(c) if c.child==job.child && c.state==ChildState::Interrupted)),interrupted);
        let requests = server.received_requests().await.ok_or("requests")?;
        let last: Value = serde_json::from_slice(&requests.last().ok_or("request")?.body)?;
        assert!(output(&last, "lost").is_some_and(|s| s.contains("interrupted")));
    }
    let journal = ievolve_supervisor::Session::open(&state, &*access.credentials, Some(&id))?;
    assert!(journal.interrupted_children().is_empty());
    Ok(())
}

#[tokio::test]
async fn finishing_a_parent_stops_and_joins_uncollected_readers_before_run_end() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    let server = MockServer::start().await;
    let access = fixture(temp.path(), &server)?;
    Mock::given(method("POST"))
        .respond_with(|request: &wiremock::Request| {
            let body = serde_json::from_slice(&request.body).unwrap_or_default();
            if !parent(&body) {
                return response(json!([answer("should never arrive")]))
                    .set_delay(Duration::from_secs(60));
            }
            if output(&body, "a").is_none() {
                return response(json!([call(
                    "delegate_start",
                    "a",
                    json!({"task":"outstanding"})
                )]));
            }
            response(json!([answer("parent finished")]))
        })
        .mount(&server)
        .await;
    let mut events = vec![];
    timeout(
        Duration::from_secs(12),
        access.run_session(&project, None, "finish", DEFAULT_LIMITS, None, |event| {
            events.push(event);
            Ok(())
        }),
    )
    .await??;
    let states = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Child(c) => Some(c.state),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(states, [ChildState::Running, ChildState::Cancelled]);
    assert!(
        matches!(events.last(), Some(AgentEvent::Timing(t)) if t.work == ievolve_core::Work::Run)
    );
    let Some(AgentEvent::Session { id }) = events.first() else {
        return Err("session".into());
    };
    let state = access.consent.state_root(&project, false)?;
    let journal = ievolve_supervisor::Session::open(&state, &*access.credentials, Some(id))?;
    assert!(journal.interrupted_children().is_empty());
    Ok(())
}

#[tokio::test]
async fn an_empty_child_allowance_does_not_launch_a_worker() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    let server = MockServer::start().await;
    let access = fixture(temp.path(), &server)?;
    reply(
        &server,
        json!([call("delegate_start", "a", json!({"task":"over budget"}))]),
    )
    .await;
    reply(&server, json!([answer("finished")])).await;
    let mut events = vec![];
    let limits = crate::Limits {
        turns: 2,
        ..DEFAULT_LIMITS
    };
    access
        .run_session(&project, None, "investigate", limits, None, |event| {
            events.push(event);
            Ok(())
        })
        .await?;
    assert!(!events.iter().any(|e| matches!(e, AgentEvent::Child(_))));
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 2);
    let last: Value = serde_json::from_slice(&requests[1].body)?;
    assert!(output(&last, "a").is_some_and(|s| s.contains("turn_limit")));
    Ok(())
}

#[tokio::test]
async fn automatic_compaction_carries_handles_without_the_child_task_or_answer() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    let server = MockServer::start().await;
    let access = fixture(temp.path(), &server)?;
    fs::write(project.join("item"), "file content")?;
    let turn = AtomicUsize::new(0);
    Mock::given(method("POST"))
        .respond_with(move |request: &wiremock::Request| {
            let body = serde_json::from_slice(&request.body).unwrap_or_default();
            if !parent(&body) {
                return response(json!([answer("child-private-answer")]));
            }
            match turn.fetch_add(1, Ordering::Relaxed) {
                0 => response(json!([call(
                    "delegate_start",
                    "a",
                    json!({"task":"child-private-question"})
                )])),
                1 => {
                    let payload = json!({"type":"response.completed","response":{
                        "output":[call("read","r",json!({"path":"item"}))],
                        "usage":{"input_tokens":200000,"output_tokens":40}
                    }});
                    ResponseTemplate::new(200).set_body_string(format!("data: {payload}\n\n"))
                }
                _ => response(json!([answer("done")])),
            }
        })
        .mount(&server)
        .await;
    let mut events = vec![];
    access
        .run_session(&project, None, "parent", DEFAULT_LIMITS, None, |event| {
            events.push(event);
            Ok(())
        })
        .await?;
    let id = events
        .iter()
        .find_map(|e| match e {
            AgentEvent::Child(c) => Some(&c.child),
            _ => None,
        })
        .ok_or("child")?;
    let summary = events
        .iter()
        .find_map(|e| match e {
            AgentEvent::Compacted { summary } => Some(summary),
            _ => None,
        })
        .ok_or("summary")?;
    assert!(summary.contains(id));
    assert!(!summary.contains("child-private"));
    Ok(())
}
