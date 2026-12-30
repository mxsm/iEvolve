use super::*;
use crate::{DEFAULT_LIMITS, LOCAL_MODEL, PermissionMode, select};
use ievolve_core::AgentEvent;
use ievolve_supervisor::Session;
use serde_json::json;

const QUESTION: &str = "What function is exported in cart.js? Check the file first.";
const CART: &str = include_str!("../../../../../tests/fixtures/js-cart/cart.js");

#[tokio::test]
async fn replay_the_local_cart_question_without_a_server() -> Result {
    use ievolve_model::{Recording, Replay};
    let temp = tempfile::tempdir()?;
    fs::write(temp.path().join("cart.js"), CART.replace("\r\n", "\n"))?;
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
    let replay = Replay::new(Recording::load(&base.join("replays/local.json"))?)?;
    let mut answer = String::new();
    let mut read = false;
    crate::question::replay_interactive(
        &replay,
        select(LOCAL_MODEL, None)?,
        temp.path(),
        QUESTION,
        false,
        None,
        |event| {
            match event {
                AgentEvent::ToolFinished { ok, .. } => read = ok,
                AgentEvent::Text(t) => answer.push_str(&t),
                AgentEvent::Usage { usd_micros, .. } => assert_eq!(usd_micros, Some(0)),
                _ => {}
            }
            Ok(())
        },
    )
    .await?;
    assert_eq!(replay.remaining()?, 0);
    assert!(read && answer.contains("totalCents"));
    Ok(())
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "requires an offline Ollama server with qwen3:1.7b"]
async fn offline_cart_question() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("repo");
    fs::create_dir(&project)?;
    fs::write(project.join("cart.js"), CART.replace("\r\n", "\n"))?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let access = temporary(temp.path(), &server, vault.clone());
    let client = access.clone().with_model(select(LOCAL_MODEL, None)?);
    let mut text = String::new();
    let mut read = false;
    let mut id = None;
    client
        .run_session(&project, None, QUESTION, DEFAULT_LIMITS, None, |e| {
            match e {
                AgentEvent::Session { id: s } => id = Some(s),
                AgentEvent::Text(t) => text.push_str(&t),
                AgentEvent::ToolStarted { name, .. } if name == "read" => read = true,
                AgentEvent::Usage { usd_micros, .. } => assert_eq!(usd_micros, Some(0)),
                _ => {}
            }
            Ok(())
        })
        .await?;
    assert!(read && text.contains("totalCents"), "{text}");
    assert!(!client.check_consent(&project));
    let log = client.connections(&project)?;
    let sent = client.watch(&project, id.as_deref().ok_or("id")?)?;
    assert_eq!(log.len(), sent.len());
    assert!(log.iter().all(|entry| entry.kind == "ollama"
        && entry.domain == "127.0.0.1"
        && entry.outcome == "attempt"));
    assert!(
        access
            .session_model(&project, id.as_deref().ok_or("id")?)?
            .local()
    );
    assert_eq!(vault.reads.load(Ordering::SeqCst), 0);
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn switching_resets_provider_content_and_sticks_without_cloud_consent() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("repo");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let mut client = temporary(temp.path(), &server, vault.clone());
    client.set(&project, true)?;
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(json!([
          {"type":"reasoning","encrypted_content":"sealed-provider-data","summary":[]},
          {"type":"message","role":"assistant","id":"old-message","content":[{"type":"output_text","text":"Ready."}]}
        ]))).expect(1).mount(&server).await;
    let mut session = None;
    client
        .run_session(
            &project,
            None,
            "Explain the cart",
            DEFAULT_LIMITS,
            None,
            |event| {
                if let AgentEvent::Session { id } = event {
                    session = Some(id);
                }
                Ok(())
            },
        )
        .await?;
    let id = session.as_deref().ok_or("session")?;
    client.set(&project, false)?;
    let reads = vault.reads.load(Ordering::SeqCst);
    let mode = PermissionMode::ReadOnly;
    let local = select(LOCAL_MODEL, None)?;
    let summary = client
        .switch_model(&project, Some(id), local.clone(), mode)?
        .ok_or("summary")?;
    assert!(summary.contains("Explain the cart"));
    assert_eq!(
        client.switch_model(&project, Some(id), local.clone(), mode)?,
        None
    );
    assert!(
        client
            .switch_model(&project, Some(id), Default::default(), mode)
            .is_err_and(|e| e.code == "project_consent_required")
    );
    let observer = temporary(temp.path(), &server, vault.clone());
    assert_eq!(observer.session_model(&project, id)?, local);
    let root = client.consent.state_root(&project, false)?;
    let current = Session::open(&root, &*vault, Some(id))?
        .history()?
        .ok_or("history")?;
    let text = String::from_utf8(ievolve_model::openai::local_body(&current)?)?;
    for raw in ["sealed-provider-data", "old-message", "encrypted_content"] {
        assert!(!text.contains(raw));
    }
    assert_eq!(reads, vault.reads.load(Ordering::SeqCst));
    Ok(())
}

#[tokio::test]
async fn opening_local_sessions_is_offline_and_does_not_grant_cloud_access() -> Result {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let access = temporary(dir.path(), &server, vault.clone());
    let local = select(LOCAL_MODEL, None)?;
    let client = access.clone().with_model(local.clone());
    let project = dir.path().join("repo");
    fs::create_dir(&project)?;
    let (_lease, id) = client.claim(&project, None)?;
    assert_eq!(client.session_model(&project, &id)?, local);
    drop(_lease);
    assert_eq!(access.session_model(&project, &id)?, local);
    assert!(!access.check_consent(&project));
    assert_eq!(vault.reads.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn a_provider_change_requires_a_fresh_conversation_even_before_the_first_request() -> Result {
    use NativeProvider::DeepSeek;
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("work");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    vault.save(DeepSeek.id(), &"other-slot".into())?;
    let access = temporary(tmp.path(), &server, vault);
    access.set(&project, true)?;
    access.set_provider(&project, DeepSeek, true)?;
    let mut ds = access
        .clone()
        .with_model(DeepSeek.select(DeepSeek.default_model(), Some("max"))?);
    let (owner, empty) = access.claim(&project, None)?;
    drop(owner);
    assert!(
        ds.switch_model(
            &project,
            Some(&empty),
            DeepSeek.select(DeepSeek.default_model(), None)?,
            PermissionMode::ReadOnly
        )
        .is_err_and(|e| e.code == "new_session_required")
    );
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(answer_with_calls(
            json!([{"type":"message","role":"assistant",
            "content":[{"type":"output_text","text":"private-history-marker"}]}]),
        ))
        .expect(1)
        .mount(&server)
        .await;
    access
        .run_session(
            &project,
            Some(&empty),
            "old-goal-marker",
            DEFAULT_LIMITS,
            None,
            |_| Ok(()),
        )
        .await?;
    let original = access.watch(&project, &empty)?;
    assert!(
        ds.run_session(&project, Some(&empty), "new", DEFAULT_LIMITS, None, |_| Ok(
            ()
        ))
        .await
        .is_err_and(|e| e.code == "new_session_required")
    );
    assert_eq!(access.watch(&project, &empty)?, original);
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(answer_with_calls(
            json!([{"type":"message","role":"assistant",
            "content":[{"type":"output_text","text":"new-response"}]}]),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let mut fresh = String::new();
    ds.run_session(&project, None, "new", DEFAULT_LIMITS, None, |e| {
        if let AgentEvent::Session { id } = e {
            fresh = id;
        }
        Ok(())
    })
    .await?;
    assert_ne!(fresh, empty);
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 2);
    let body = std::str::from_utf8(&requests[1].body)?;
    assert!(!body.contains("old-goal-marker") && !body.contains("private-history-marker"));
    let mut other = access.clone();
    assert!(
        other
            .switch_model(
                &project,
                Some(&fresh),
                Default::default(),
                PermissionMode::ReadOnly
            )
            .is_err_and(|e| e.code == "new_session_required")
    );
    assert_eq!(access.session_model(&project, &fresh)?.effort, "max");
    Ok(())
}

#[tokio::test]
async fn old_journals_recover_only_from_authenticated_model_metadata() -> Result {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("work");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access =
        temporary(tmp.path(), &server, vault.clone()).with_model(select("deepseek-flash", None)?);
    access.set(&project, true)?;
    access.set_provider(&project, NativeProvider::DeepSeek, true)?;
    let root = access.consent.state_root(&project, true)?;
    let mut legacy = Session::open(&root, &*vault, None)?;
    let client = access.provider(project.clone(), PriceTable::default(), |_| {})?;
    let req = request(&client)?;
    legacy.sent(&req, &ievolve_model::openai::response_body(&req)?)?;
    let id = legacy.id().to_owned();
    drop(legacy);
    assert_eq!(
        access.session_model(&project, &id)?,
        crate::Selection::default()
    );
    let key = access.remember_project(&project)?;
    for model in [None, Some("unknown-model")] {
        let mut legacy = Session::open(&root, &*vault, None)?;
        if let Some(model) = model {
            legacy.select_model(model, "high")?;
        }
        legacy.record_event(&AgentEvent::Text(
            "Original display remains readable".into(),
        ))?;
        let id = legacy.id().to_owned();
        drop(legacy);
        assert!(
            access
                .session_model(&project, &id)
                .is_err_and(|e| e.code == "original_model_unknown")
        );
        let desktop = crate::desktop::Desktop::new(access.clone());
        let route = format!("{key}-{id}");
        let view = desktop.session(&route)?;
        assert_eq!(view.data.data.can_take_over, Some(false));
        assert_eq!(view.data.data.can_control, Some(false));
        assert_eq!(
            view.data.data.problem.as_ref().map(|p| p.code.as_str()),
            Some("original_model_unknown")
        );
        assert!(serde_json::to_string(&view.data)?.contains("Original display remains readable"));
        assert!(matches!(
            desktop.act(crate::desktop::Action::TakeOver {
                id: route,
                after: view.seq,
                mode: crate::desktop::GrantMode::Read
            }),
            crate::desktop::ActionResult::Refused { .. }
        ));
        assert!(
            access
                .run_session(
                    &project,
                    Some(&id),
                    "never send",
                    DEFAULT_LIMITS,
                    None,
                    |_| Ok(())
                )
                .await
                .is_err_and(|e| e.code == "original_model_unknown")
        );
    }
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    Ok(())
}
