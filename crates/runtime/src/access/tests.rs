use super::*;
use ievolve_core::{ModelProvider, ModelRequest, NewInput};
use ievolve_model::openai::{DEFAULT_EFFORT, DEFAULT_MODEL};
use secrecy::{ExposeSecret, SecretString};
use std::{
    fs,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const FAKE: &str = "synthetic-only-credential";

#[derive(Default)]
struct FakeStore {
    value: Mutex<Option<SecretString>>,
    reads: AtomicUsize,
}
impl Credentials for FakeStore {
    fn save(&self, name: &str, secret: &SecretString) -> std::result::Result<(), CredentialError> {
        assert_eq!(name, NAME);
        *self
            .value
            .lock()
            .map_err(|_| CredentialError::Unavailable)? = Some(secret.clone());
        Ok(())
    }
    fn get(&self, name: &str) -> std::result::Result<SecretString, CredentialError> {
        assert_eq!(name, NAME);
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.value
            .lock()
            .map_err(|_| CredentialError::Unavailable)?
            .clone()
            .ok_or(CredentialError::Missing)
    }
}
fn temporary(root: &Path, server: &MockServer, credentials: Arc<FakeStore>) -> CloudAccess {
    CloudAccess {
        consent: Arc::new(ConsentStore::new(root.join("state"))),
        credentials,
        endpoint: server.uri(),
    }
}

#[tokio::test]
async fn validation_precedes_storage_and_leaves_source_untouched() -> Result {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("import");
    fs::write(&file, FAKE)?;
    let vault = Arc::new(FakeStore::default());
    for status in [401, 200] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(
                ResponseTemplate::new(status)
                    .set_body_json(serde_json::json!({"data":[],"error":{"message":FAKE}})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let access = temporary(dir.path(), &server, vault.clone());
        let result = access.import(&file).await;
        assert!(!format!("{result:?}").contains(FAKE));
        assert_eq!(result.is_ok(), status == 200);
        assert_eq!(vault.get(NAME).is_ok(), status == 200);
        assert_eq!(fs::read_to_string(&file)?, FAKE);
    }
    assert_eq!(vault.get(NAME)?.expose_secret(), FAKE);
    Ok(())
}

fn request(client: &OpenAi) -> Result<ModelRequest> {
    Ok(ModelRequest {
        model: DEFAULT_MODEL.into(),
        effort: DEFAULT_EFFORT.into(),
        tools: [].into(),
        items: vec![client.encode(NewInput::User(format!("Do not send {FAKE}")))?],
        max_output_tokens: 128,
    })
}

#[tokio::test]
async fn all_project_calls_and_retries_check_live_consent_before_reading_a_secret() -> Result {
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("project");
    fs::create_dir_all(project.join(".ievolve"))?;
    fs::write(project.join(".ievolve/config.json"), r#"{"openai":true}"#)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = Arc::new(temporary(dir.path(), &server, vault.clone()));
    let revoke = access.clone();
    let target = project.clone();
    let client = access.provider(project.clone(), PriceTable::default(), move |report| {
        assert!(!format!("{report:?}").contains(FAKE));
        if matches!(report, Report::Retry { .. }) {
            assert!(revoke.set(&target, false).is_ok());
        }
    })?;
    let req = request(&client)?;
    for allowed in [false, true, false] {
        if allowed {
            access.set(&project, true)?;
            Mock::given(method("POST"))
                .and(path("/v1/responses"))
                .respond_with(ResponseTemplate::new(503).insert_header("retry-after-ms", "1"))
                .expect(1)
                .mount(&server)
                .await;
        } else {
            assert!(client.count_tokens(&req).await.is_err());
            assert!(client.list_models().await.is_err());
        }
        let mut stream = client.stream(&req).await?;
        let result = tokio::time::timeout(Duration::from_secs(3), stream.next()).await?;
        assert!(
            matches!(result,Some(Err(ModelError::NeedsUser{ref code})) if code=="project_consent_required")
        );
        assert!(!format!("{result:?}").contains(FAKE));
    }
    let log = server.received_requests().await.ok_or("mock log")?;
    assert_eq!(log.len(), 1);
    assert_eq!(vault.reads.load(Ordering::SeqCst), 1);
    let body = std::str::from_utf8(&log[0].body)?;
    assert!(body.contains("[REDACTED]"));
    assert!(!body.contains(FAKE));
    assert_eq!(
        body.as_bytes(),
        ievolve_model::openai::response_body(&sanitize_request(&req, &FAKE.into())?)?
    );
    check_no_secret(&dir.path().join("state"))?;
    Ok(())
}

#[tokio::test]
async fn saved_session_uses_the_sanitized_request_and_no_headers() -> Result {
    use ievolve_core::{ModelEvent, Stop};
    use ievolve_model::{Recording, Turn};
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("example");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(dir.path(), &server, vault);
    access.set(&project, true)?;
    let client = access.provider(project, PriceTable::default(), |_| {})?;
    let req = request(&client)?;
    let completed = serde_json::json!({"type":"response.completed","response":{
        "output":[], "usage":{"input_tokens":10,"output_tokens":2}
    }});
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(format!("data: {completed}\n\n"), "text/event-stream"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let mut stream = client.stream(&req).await?;
    let event = stream.next().await.ok_or("missing event")??;
    assert!(matches!(
        event,
        ModelEvent::Finished {
            stop: Stop::Complete,
            ..
        }
    ));
    let requests = server.received_requests().await.ok_or("no requests")?;
    let sanitized = sanitize_request(&req, &FAKE.into())?;
    assert_eq!(
        ievolve_model::openai::response_body(&sanitized)?,
        requests[0].body
    );
    let session = Recording {
        model: req.model,
        effort: req.effort,
        date: "2026-12-26".into(),
        turns: vec![Turn {
            request: sanitized,
            events: vec![event],
        }],
    };
    let recording = dir.path().join("recording.json");
    session.save(&recording)?;
    let saved = fs::read_to_string(recording)?;
    assert!(saved.contains("[REDACTED]"));
    assert!(!saved.to_lowercase().contains("authorization"));
    check_no_secret(dir.path())?;
    Ok(())
}

fn check_no_secret(root: &Path) -> Result {
    for file in fs::read_dir(root)? {
        let path = file?.path();
        if path.is_dir() {
            check_no_secret(&path)?;
        } else {
            assert!(!String::from_utf8_lossy(&fs::read(path)?).contains(FAKE));
        }
    }
    Ok(())
}

#[tokio::test]
async fn question_requires_consent_before_any_request() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("repo");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let access = temporary(temp.path(), &server, vault.clone());
    let err = access
        .question(&project, "Hello", crate::DEFAULT_LIMITS, None, |_| Ok(()))
        .await
        .err()
        .ok_or("unexpected success")?;
    assert_eq!(err.code, "project_consent_required");
    assert_eq!(vault.reads.load(Ordering::SeqCst), 0);
    assert!(
        server
            .received_requests()
            .await
            .ok_or("mock log")?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn budget_blocks_first_send_or_retry_before_spending() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("repo");
    fs::create_dir(&project)?;
    for (usd_micros, expected) in [(1, 0usize), (35_000, 1)] {
        let server = MockServer::start().await;
        let vault = Arc::new(FakeStore::default());
        vault.save(NAME, &FAKE.into())?;
        let access = temporary(temp.path(), &server, vault);
        access.set(&project, true)?;
        // No terminal receipt. Keep the reservation when retrying.
        Mock::given(method("POST"))
            .and(path("/v1/responses"))
            .respond_with(ResponseTemplate::new(200).set_body_string("data: [DONE]\n\n"))
            .mount(&server)
            .await;
        let limits = crate::Limits {
            turns: 2,
            usd_micros,
        };
        let err = access
            .question(&project, "Hello", limits, None, |_| Ok(()))
            .await
            .err()
            .ok_or("unexpected success")?;
        assert_eq!(err.code, "cost_limit");
        assert_eq!(
            server.received_requests().await.ok_or("mock log")?.len(),
            expected
        );
    }
    Ok(())
}

#[tokio::test]
async fn sanitized_question_replays_with_the_same_tools_and_exact_prefix() -> Result {
    use ievolve_core::AgentEvent;
    use ievolve_model::{Recording, Replay};
    use serde_json::json;
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("repo");
    fs::create_dir(&project)?;
    fs::write(project.join("input.txt"), "Small example\n")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&project, true)?;
    let reply = |items, cached| {
        let value = json!({"type":"response.completed","response":{"output":items,"usage":{
            "input_tokens":1500,"input_tokens_details":{"cached_tokens":cached},"output_tokens":20}}});
        ResponseTemplate::new(200).set_body_string(format!("data: {value}\n\n"))
    };
    let call = json!([{"type":"reasoning","id":"internal-1","encrypted_content":"opaque","summary":[]},
        {"id":"internal-2","call_id":"original-id","type":"function_call","name":"read","arguments":r#"{"path":"input.txt"}"#}]);
    let answer = json!([{"type":"message","id":"internal-3","role":"assistant","content":[{"type":"output_text","text":"Small example"}]}]);
    for (output, cache) in [(call, 0), (answer, 1024)] {
        Mock::given(method("POST"))
            .and(path("/v1/responses"))
            .respond_with(reply(output, cache))
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;
    }
    let record = temp.path().join("test.json");
    let mut events = Vec::new();
    let goal = format!("What is in input.txt? {FAKE}");
    access
        .question(
            &project,
            &goal,
            crate::DEFAULT_LIMITS,
            Some(&record),
            |event| {
                events.push(event);
                Ok(())
            },
        )
        .await?;
    assert!(events.contains(&AgentEvent::Text("Small example".into())));
    assert!(events.iter().any(
        |e| matches!(e,AgentEvent::Usage{tokens,usd_micros:Some(628)} if tokens.cached ==1024)
    ));
    let raw = fs::read_to_string(&record)?;
    for private in [FAKE, "original-id", "internal-", "opaque"] {
        assert!(!raw.contains(private));
    }
    let data = Recording::load(&record)?;
    assert_eq!(data.turns.len(), 2);
    let second = &data.turns[1].request;
    assert!(second.items.starts_with(&data.turns[0].request.items));
    assert!(
        second
            .items
            .last()
            .ok_or("missing output")?
            .raw
            .get()
            .contains("Small example")
    );
    let logs = server.received_requests().await.ok_or("mock log")?;
    for log in &logs {
        let body = std::str::from_utf8(&log.body)?;
        assert!(!body.contains(FAKE));
        assert!(body.contains("[REDACTED]"));
        let v: serde_json::Value = serde_json::from_str(body)?;
        let tools = v["tools"].as_array().ok_or("tools")?;
        assert_eq!(tools.len(), 2);
        assert!(tools.iter().all(|t| t["strict"] == true));
    }
    let replay = Replay::new(data)?;
    crate::question::drive(
        &replay,
        &project,
        "What is in input.txt? [REDACTED]",
        crate::DEFAULT_LIMITS,
        |_| Ok(()),
    )
    .await?;
    assert_eq!(replay.remaining()?, 0);
    Ok(())
}
