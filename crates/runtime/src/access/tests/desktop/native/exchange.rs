//! Run the same read-only conversation on loopback by default and on a real
//! provider only when explicitly selected. Both paths use an in-memory vault.
use super::*;

#[tokio::test]
async fn both_providers_import_read_reopen_and_stop_at_revocation() -> Result {
    for provider in NativeProvider::ALL {
        let tmp = tempfile::tempdir()?;
        let server = MockServer::start().await;
        let owner = temporary(tmp.path(), &server, Arc::new(FakeStore::default()));
        let file = tmp.path().join("private-input");
        fs::write(&file, FAKE)?;
        let (models, responses) = match provider {
            NativeProvider::OpenAi => ("/v1/models", "/v1/responses"),
            NativeProvider::DeepSeek => ("/models", "/responses"),
        };
        let auth = || wiremock::matchers::header("authorization", format!("Bearer {FAKE}"));
        Mock::given(method("GET"))
            .and(path(models))
            .and(auth())
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"data":[{"id":provider.default_model()}]})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let reply = |text: &str| {
            json!([{
                "type":"message","role":"assistant","content":[{"type":"output_text","text":text}]
            }])
        };
        for output in [
            json!([{"type":"function_call","name":"read","call_id":"read-cart",
                "arguments":json!({"path":"cart.js"}).to_string()}]),
            reply("marigold aqua"),
            reply("aqua"),
        ] {
            Mock::given(method("POST"))
                .and(path(responses))
                .and(auth())
                .respond_with(answer_with_calls(output))
                .up_to_n_times(1)
                .expect(1)
                .mount(&server)
                .await;
        }
        exercise(provider, owner, tmp.path(), file, "127.0.0.1").await?;
        let requests = server.received_requests().await.ok_or("requests")?;
        assert_eq!(requests.len(), 4);
        assert!(requests[0].body.is_empty());
        for (i, request) in requests[1..].iter().enumerate() {
            let body: serde_json::Value = serde_json::from_slice(&request.body)?;
            assert_eq!(body["model"], provider.default_model());
            let input = body["input"].to_string();
            assert!(!input.contains(FAKE) && !input.contains("private-input"));
            match i {
                0 => assert!(!input.contains("marigold")),
                1 => assert!(
                    input.contains("function_call_output")
                        && input.contains("read-cart")
                        && input.contains("marigold")
                ),
                _ => assert!(
                    input.contains("marigold aqua") && input.contains("second property name")
                ),
            }
        }
    }
    Ok(())
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "paid two-turn DeepSeek check with an explicitly supplied credential file"]
async fn live_deepseek_desktop() -> Result {
    paid(NativeProvider::DeepSeek, "IEVOLVE_TEST_DEEPSEEK_KEY_FILE").await
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "paid two-turn OpenAI check with an explicitly supplied credential file"]
async fn live_openai_desktop() -> Result {
    paid(NativeProvider::OpenAi, "IEVOLVE_TEST_OPENAI_KEY_FILE").await
}

#[cfg(feature = "live")]
async fn paid(provider: NativeProvider, variable: &str) -> Result {
    let file = PathBuf::from(std::env::var_os(variable).ok_or("missing credential file")?);
    let tmp = tempfile::tempdir()?;
    let mut owner = crate::desktop::test_client(tmp.path());
    owner.endpoint = "https://api.openai.com".into();
    exercise(provider, owner, tmp.path(), file, provider.host()).await
}

async fn exercise(
    provider: NativeProvider,
    owner: CloudAccess,
    base: &Path,
    file: PathBuf,
    expected_host: &str,
) -> Result {
    let project = base.join("cart");
    fs::create_dir(&project)?;
    let source = "export const item = { marigold: 3, aqua: 7 };\n";
    fs::write(project.join("cart.js"), source)?;
    let key = owner.remember_project(&project)?;
    let prompts = Prompts::default();
    let desktop = Desktop::new(owner.clone()).with_prompts(prompts.clone());
    for op in [Grant, Import] {
        let selected = (op == Import).then(|| file.clone());
        let result = review(
            &desktop,
            &prompts,
            change(&desktop, &key, provider, op)?,
            true,
            selected,
        )
        .await??;
        assert!(matches!(result, ActionResult::Done { .. }));
    }
    let setup = Action::CompleteNativeSetup(CompleteNativeSetup {
        project: key.clone(),
        revision: desktop.native_connections(&key)?.data.revision,
        preferences: desktop.preferences()?.data.revision,
        provider,
    });
    assert!(matches!(desktop.act(setup), ActionResult::Done { .. }));
    let desktop = Desktop::new(owner.clone()).configured()?;
    let home = desktop.home(home(&key))?.data;
    assert_eq!(home.model.as_deref(), Some(provider.default_model()));
    let begin = start(&key, &home.revision.ok_or("missing preview")?, vec![]);
    desktop.guard_window(&begin)?;
    let ActionResult::Done { session: Some(id) } = desktop.act(begin) else {
        return Err("read-only start failed".into());
    };
    await_task(&desktop, &id).await?;
    let initial = desktop.session(&id)?.data.data;
    if let Some(problem) = initial.problem {
        return Err(format!("first turn stopped ({})", problem.code).into());
    }
    assert!(matches!(initial.mode, GrantMode::Read));
    assert!(
        initial
            .items
            .iter()
            .any(|item| matches!(item, SessionItem::Text { text }
        if text.contains("marigold") && text.contains("aqua")))
    );
    let session = id.split_once('-').ok_or("route")?.1;
    let events = owner.events(&project, session, 0)?;
    let call = events
        .iter()
        .find_map(|event| match &event.event {
            ievolve_core::AgentEvent::ToolStarted { id, name, .. } if name == "read" => Some(id),
            _ => None,
        })
        .ok_or("missing read")?;
    assert!(events.iter().any(|event| matches!(&event.event,
        ievolve_core::AgentEvent::ToolFinished { id, ok: true } if id == call)));
    drop(desktop);
    let reopened = Desktop::new(owner.clone()).configured()?;
    let follow = || Action::Message {
        id: id.clone(),
        text: "Without using tools, repeat only the second property name from your last answer."
            .into(),
        queue: false,
        pasted: None,
        model_choice: None,
        after: None,
    };
    reopened.guard_window(&follow())?;
    assert!(matches!(reopened.act(follow()), ActionResult::Done { .. }));
    await_task(&reopened, &id).await?;
    let second = reopened.session(&id)?.data.data;
    if let Some(problem) = second.problem {
        return Err(format!("follow-up stopped ({})", problem.code).into());
    }
    assert!(
        second
            .items
            .iter()
            .rev()
            .find_map(|item| match item {
                SessionItem::Text { text } => Some(text),
                _ => None,
            })
            .is_some_and(|text| text.contains("aqua") && !text.contains("marigold"))
    );
    let log = owner.connections(&project)?;
    assert!(log.len() >= 4);
    assert!(
        log.iter()
            .all(|row| row.kind == provider.id() && row.domain == expected_host)
    );
    owner.set_provider(&project, provider, false)?;
    assert!(matches!(
        reopened.act(follow()),
        ActionResult::Refused { .. }
    ));
    assert_eq!(owner.connections(&project)?.len(), log.len());
    assert_eq!(fs::read_dir(&project)?.count(), 1);
    assert_eq!(fs::read_to_string(project.join("cart.js"))?, source);
    println!(
        "{} passed setup, read, reopen, follow-up and revoke ({} audited requests)",
        provider.label(),
        log.len()
    );
    Ok(())
}
