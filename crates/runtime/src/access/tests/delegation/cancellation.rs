use super::*;
use crate::{Action, Control, PermissionMode, SessionOptions, Writes};
use tokio::time::timeout;

#[tokio::test]
async fn cancelling_parallel_children_releases_the_parent_for_resume() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault.clone());
    access.set(&project, true)?;
    reply(
        &server,
        json!([
            call("delegate", "left", json!({"task":"Inspect readers"})),
            call("delegate", "right", json!({"task":"Inspect writers"})),
        ]),
    )
    .await;
    let stalled = Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(
            answer_with_calls(json!([answer("too late")])).set_delay(Duration::from_secs(60)),
        )
        .expect(2)
        .mount_as_scoped(&server)
        .await;
    let control = Control::default();
    let mut events = vec![];
    let action = Action::Run {
        goal: "Investigate compatibility",
        options: SessionOptions {
            id: None,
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
    };
    {
        let run = access.act_controlled(&project, action, control.clone(), |update| {
            events.push(update.event);
            Ok(())
        });
        tokio::pin!(run);
        // Both children must reach the provider while the first response is stalled.
        tokio::select! {
            result = &mut run => panic!("parent exited before both child requests: {result:?}"),
            ready = timeout(Duration::from_secs(15), stalled.wait_until_satisfied()) => ready?,
        }
        control.cancel();
        let result = timeout(Duration::from_secs(3), run).await?;
        assert!(result.is_err_and(|e| e.code == "interrupted"));
    }
    let requests = stalled.received_requests().await;
    for task in ["Inspect readers", "Inspect writers"] {
        assert!(
            requests
                .iter()
                .any(|r| String::from_utf8_lossy(&r.body).contains(task))
        );
    }
    drop(stalled);
    let Some(AgentEvent::Session { id }) = events.first() else {
        return Err("missing parent session".into());
    };
    for call in ["left", "right"] {
        assert!(events.contains(&AgentEvent::ToolFinished {
            id: call.into(),
            ok: false
        }));
    }
    drop(access);
    let reopened = temporary(temp.path(), &server, vault);
    reply(
        &server,
        json!([call("delegate", "again", json!({"task":"Inspect readers"}))]),
    )
    .await;
    reply(&server, json!([answer("reader report")])).await;
    reply(&server, json!([answer("finished")])).await;
    reopened
        .run_session(&project, Some(id), "Continue", DEFAULT_LIMITS, None, |_| {
            Ok(())
        })
        .await?;
    let parent = reopened.watch(&project, id)?;
    assert_eq!(parent.len(), 3);
    assert!(std::str::from_utf8(&parent[2])?.contains("reader report"));
    assert_eq!(
        server
            .received_requests()
            .await
            .ok_or("missing requests")?
            .len(),
        6
    );
    Ok(())
}
