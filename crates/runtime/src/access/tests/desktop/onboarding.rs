use super::settings::{Check, cart};
use super::*;
use serde_json::json;

#[tokio::test]
async fn reopening_in_read_only_mode_refuses_model_writes_and_commands() -> Result {
    for (tool, args) in [
        ("write", json!({"path":"note","content":"changed"})),
        (
            "shell",
            json!({"command":"echo changed > note","background":false}),
        ),
    ] {
        let temp = tempfile::tempdir()?;
        let server = MockServer::start().await;
        let vault = Arc::new(FakeStore::default());
        vault.save(NAME, &FAKE.into())?;
        let access = temporary(temp.path(), &server, vault);
        let project = temp.path().join("cart");
        fs::create_dir(&project)?;
        let key = access.remember_project(&project)?;
        access.set(&project, true)?;
        let initial = Desktop::new(access.clone());
        assert!(matches!(
            initial.act(Action::FinishSetup {
                revision: initial.preferences()?.data.revision,
                project: Some(key.clone()),
                read_only: true,
                set_default: None,
            }),
            ActionResult::Done { .. }
        ));
        let desktop = Desktop::new(access);
        Mock::given(method("POST")).and(path("/v1/responses"))
          .respond_with(answer_with_calls(json!([{"type":"function_call","name":tool,"call_id":tool,"arguments":args.to_string()}])))
          .up_to_n_times(1).expect(1).mount(&server).await;
        Mock::given(method("POST")).and(path("/v1/responses"))
          .respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done"}]}])))
          .up_to_n_times(1).mount(&server).await;
        let rev = desktop.home(home(&key))?.data.revision.ok_or("revision")?;
        let ActionResult::Done { session: Some(id) } = desktop.act(start(&key, &rev, vec![]))
        else {
            return Err("no session".into());
        };
        await_task(&desktop, &id).await?;
        assert!(!project.join("note").try_exists()?);
        let calls = server.received_requests().await.ok_or("requests")?;
        let body: serde_json::Value = calls[0].body_json()?;
        assert!(
            body["tools"]
                .as_array()
                .ok_or("tools")?
                .iter()
                .any(|t| t["name"] == tool)
        );
        // Keep the existing model contract and verify denial at execution time.
        assert_eq!(calls.len(), 2);
        let denial = if tool == "write" {
            "Workspace writes are disabled."
        } else {
            "The command was not run."
        };
        assert!(
            std::str::from_utf8(&calls[1].body)?.contains(denial),
            "{tool} denial missing"
        );
    }
    Ok(())
}

#[tokio::test]
async fn first_task_after_setup() -> Result {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/desktop-setup.json");
    cart(&path, None, Check::Setup).await
}

#[cfg(all(feature = "learning", feature = "live"))]
#[tokio::test]
#[ignore = "One paid read-only turn after desktop setup"]
async fn record_desktop_setup() -> Result {
    let path = std::env::var_os("IEVOLVE_TEST_DIALOG_RECORD").ok_or("missing destination")?;
    assert!(!Path::new(&path).try_exists()?);
    cart(
        Path::new(&path),
        Some(super::super::practice::example_provider),
        Check::Setup,
    )
    .await
}
