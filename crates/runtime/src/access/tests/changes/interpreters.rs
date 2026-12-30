use super::*;
use ievolve_core::{CheckShell, NativeTools};

#[tokio::test]
async fn a_new_session_tells_the_model_which_shell_is_available() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    for writable in [true, false] {
        complete(&server).await;
        let mut task = options();
        task.checks.clear();
        if !writable {
            task.writes = Writes::Disabled;
        }
        access.run(&root, "Inspect", task, |_| Ok(())).await?;
    }
    let requests = server.received_requests().await.ok_or("missing requests")?;
    assert_eq!(requests.len(), 2);
    for request in requests {
        let payload: Value = serde_json::from_slice(&request.body)?;
        let intro = payload["input"][0].to_string();
        let tools = payload["tools"].as_array().ok_or("no tools")?;
        let description = tools
            .iter()
            .find(|v| v["name"] == "shell")
            .and_then(|v| v["description"].as_str())
            .ok_or("no shell")?;
        let windows = CheckShell::native() == CheckShell::PowerShell;
        assert_eq!(
            description.starts_with(NativeTools::POWERSHELL_PREFIX),
            windows
        );
        assert_eq!(intro.contains("Windows PowerShell 5.1"), windows);
        assert_eq!(intro.contains("Linux"), !windows);
    }
    Ok(())
}

#[tokio::test]
async fn a_restored_foreign_tool_definition_cannot_launch_a_command() -> Result {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    let foreign = match CheckShell::native() {
        CheckShell::PosixSh => NativeTools::PowerShell,
        CheckShell::PowerShell => NativeTools::Results,
    };
    complete(&server).await;
    let mut id = None;
    access
        .clone()
        .with_toolset(foreign)
        .run(&root, "Inspect", options(), |e| {
            if let AgentEvent::Session { id: session } = e {
                id = Some(session);
            }
            Ok(())
        })
        .await?;
    mock(
        &server,
        json!([
            call(
                "foreground",
                "shell",
                json!({"command":"exit 0","background":false})
            ),
            call(
                "background",
                "shell",
                json!({"command":"exit 0","background":true})
            ),
            call("check", "run_check", json!({"command":"exit 0"}))
        ]),
    )
    .await;
    complete(&server).await;
    let session = id.ok_or("missing session")?;
    let mut failed = vec![];
    access
        .run(
            &root,
            "Continue",
            SessionOptions {
                id: Some(&session),
                ..options()
            },
            |e| {
                match e {
                    AgentEvent::ToolFinished { id, ok } => {
                        assert!(!ok);
                        failed.push(id);
                    }
                    AgentEvent::ApprovalRequested { .. } => panic!("foreign command offered"),
                    _ => {}
                }
                Ok(())
            },
        )
        .await?;
    failed.sort();
    assert_eq!(failed, ["background", "check", "foreground"]);
    let requests = server.received_requests().await.ok_or("missing requests")?;
    let last = requests.last().ok_or("no response")?;
    assert_eq!(
        std::str::from_utf8(&last.body)?
            .matches("shell_mismatch")
            .count(),
        3
    );
    Ok(())
}
