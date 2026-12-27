use super::*;
use crate::{
    PermissionMode, SessionOptions, Writes,
    eval::{Class, Import},
    evidence::Kind,
};
use ievolve_core::{AgentEvent, Check, Verdict};
use serde_json::{Value, json};

const GOAL: &str = "Fix the cart total and add a regression test.";
const REQUIREMENT: &str = "Cart total";
const TEST: &str = "from cart import total\nassert total == 1\nprint('cart verified')\n";

async fn native_turn(access: &CloudAccess, project: &Path, server: &MockServer) -> Result<String> {
    let call = |id: &str, name: &str, args: Value| {
        json!({
            "type": "function_call",
            "call_id": id,
            "name": name,
            "arguments": args.to_string()
        })
    };
    let calls = json!([
        call("read", "read", json!({"path":"cart.py"})),
        call(
            "fix",
            "edit",
            json!({"path":"cart.py","old_string":"total = 0","new_string":"total = 1"})
        ),
        call(
            "test",
            "write",
            json!({"path":"test_cart.py","content":TEST})
        )
    ]);
    let done = json!([{
        "type": "message",
        "role": "assistant",
        "content": [{"type":"output_text","text":"Done"}]
    }]);
    for output in [calls, done] {
        Mock::given(method("POST"))
            .and(path("/v1/responses"))
            .respond_with(answer_with_calls(output))
            .up_to_n_times(1)
            .mount(server)
            .await;
    }
    let options = SessionOptions {
        id: None,
        limits: crate::DEFAULT_LIMITS,
        record: None,
        mode: PermissionMode::Auto,
        writes: Writes::Project { denied: vec![] },
        checks: vec![Check {
            requirement: REQUIREMENT.into(),
            command: "python3 -B test_cart.py".into(),
        }],
        remove_checks: vec![],
        plan: false,
        approve_plan: false,
        user: None,
    };
    let mut events = vec![];
    access
        .run(project, GOAL, options, |event| {
            events.push(event);
            Ok(())
        })
        .await?;
    let Some(AgentEvent::Session { id }) = events.first() else {
        return Err("missing session".into());
    };
    assert!(events.contains(&AgentEvent::Checkpoint { message: 1 }));
    assert!(events.iter().any(|event| matches!(event,
        AgentEvent::Summary { verdict: Verdict::Passed, changed, checks }
        if changed == &["cart.py", "test_cart.py"] && checks.len() == 1
        && checks[0].output.contains("cart verified")
    )));
    assert_eq!(fs::read_to_string(project.join("cart.py"))?, "total = 1\n");
    assert_eq!(fs::read_to_string(project.join("test_cart.py"))?, TEST);
    Ok(id.clone())
}

#[tokio::test]
#[ignore = "requires the real sandbox, process helper and Python 3"]
async fn native_task_import_requires_collected_evidence() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let open = || temporary(temp.path(), &server, vault.clone());
    for (name, collect) in [("opted-in", true), ("default", false)] {
        let project = temp.path().join(name);
        fs::create_dir(&project)?;
        fs::write(project.join("cart.py"), "total = 0\n")?;
        let access = open();
        access.set(&project, true)?;
        assert!(!access.collecting(&project)?);
        if collect {
            access.set_collection(&project, true)?;
        }
        let session = native_turn(&access, &project, &server).await?;
        drop(access);

        // Neither live file can produce a valid evaluation after these edits.
        fs::write(project.join("cart.py"), "total = 0\n")?;
        fs::write(project.join("test_cart.py"), [0, 255])?;
        let access = open();
        let evidence = access.evidence(&project, None)?;
        let prepare = |path: &str| {
            access.prepare_evaluation(
                &project,
                Class::Regression,
                Import::Task {
                    session: &session,
                    message: 1,
                    requirement: Some(REQUIREMENT),
                    hidden: &[path.into()],
                },
            )
        };
        if collect {
            assert!(
                evidence
                    .iter()
                    .any(|e| e.kind == Kind::Goal && e.text == GOAL)
            );
            assert!(evidence.iter().any(|e| e.kind == Kind::Check));
            let preview = prepare("test_cart.py")?.preview();
            assert_eq!(preview.origin, "task");
            assert_eq!(
                (
                    preview.initial_files,
                    preview.changed_files,
                    preview.hidden_files
                ),
                (1, 1, 1)
            );
            assert!(prepare("cart.py").is_err());
        } else {
            assert!(evidence.is_empty());
            assert!(prepare("test_cart.py").is_err());
            access.set_collection(&project, true)?;
            assert!(prepare("test_cart.py").is_err());
        }
        assert_eq!(fs::read_to_string(project.join("cart.py"))?, "total = 0\n");
        assert_eq!(fs::read(project.join("test_cart.py"))?, [0, 255]);
        assert!(access.evaluations(&project)?.is_empty());
    }
    assert_eq!(server.received_requests().await.ok_or("requests")?.len(), 4);
    Ok(())
}
