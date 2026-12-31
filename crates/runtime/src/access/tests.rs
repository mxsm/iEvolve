use super::*;
#[cfg(feature = "learning")]
mod action_record;
#[cfg(feature = "learning")]
mod background;
#[cfg(feature = "learning")]
mod background_model;
mod brief;
mod delegation;
mod desktop;
#[cfg(feature = "learning")]
mod eval_holdout;
#[cfg(feature = "learning")]
mod eval_native;
mod evidence;
#[cfg(feature = "learning")]
mod imports;
mod mcp;
mod memory;
#[cfg(feature = "learning")]
mod orders;
#[cfg(feature = "learning")]
mod pack_actions;
mod pictures;
#[cfg(feature = "learning")]
pub(crate) mod pins;
#[cfg(feature = "learning")]
mod practice;
#[cfg(feature = "learning")]
mod proposals;
#[cfg(feature = "learning")]
mod retrospective;
mod review;
mod routing;
mod skills;
mod web;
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

// A configured private value with no recognizable prefix and an unrelated
// token-shaped value exercise the two redaction paths independently.
pub(crate) fn marked_output() -> String {
    format!("wrong sum {FAKE} sk-{}", "z".repeat(25))
}

pub(crate) fn assert_scrubbed(text: &str) {
    for marker in [FAKE, &"z".repeat(25), "journal-only-quote"] {
        assert!(!text.contains(marker), "private fixture escaped");
    }
}

#[derive(Default)]
pub(crate) struct FakeStore {
    value: Mutex<Option<SecretString>>,
    storage: Mutex<std::collections::HashMap<String, SecretString>>,
    reads: AtomicUsize,
}
impl Credentials for FakeStore {
    fn save(&self, name: &str, secret: &SecretString) -> std::result::Result<(), CredentialError> {
        if name.starts_with("storage-") || name == "deepseek" {
            self.storage
                .lock()
                .map_err(|_| CredentialError::Unavailable)?
                .insert(name.into(), secret.clone());
            return Ok(());
        }
        assert_eq!(name, NAME);
        *self
            .value
            .lock()
            .map_err(|_| CredentialError::Unavailable)? = Some(secret.clone());
        Ok(())
    }
    fn get(&self, name: &str) -> std::result::Result<SecretString, CredentialError> {
        if name.starts_with("storage-") || name == "deepseek" {
            return self
                .storage
                .lock()
                .map_err(|_| CredentialError::Unavailable)?
                .get(name)
                .cloned()
                .ok_or(CredentialError::Missing);
        }
        assert_eq!(name, NAME);
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.value
            .lock()
            .map_err(|_| CredentialError::Unavailable)?
            .clone()
            .ok_or(CredentialError::Missing)
    }
    fn remove(&self, name: &str) -> std::result::Result<(), CredentialError> {
        if name == "deepseek" {
            return self
                .storage
                .lock()
                .map_err(|_| CredentialError::Unavailable)?
                .remove(name)
                .map(drop)
                .ok_or(CredentialError::Missing);
        }
        assert_eq!(name, NAME);
        self.value
            .lock()
            .map_err(|_| CredentialError::Unavailable)?
            .take()
            .map(drop)
            .ok_or(CredentialError::Missing)
    }
}
impl CloudAccess {
    /// Match the native tool generation in a loopback recording. All requests
    /// still go through the normal byte-for-byte comparison.
    pub(crate) fn for_recording(self, recording: &ievolve_model::Recording) -> Self {
        let tools = recording
            .turns
            .first()
            .map(|turn| turn.request.native_tools())
            .unwrap_or_default();
        self.with_toolset(tools)
    }
}

pub(crate) fn temporary(
    root: &Path,
    server: &MockServer,
    credentials: Arc<FakeStore>,
) -> CloudAccess {
    CloudAccess {
        bundled_skills: &[],
        selection: None,
        folder: None,
        lease: None,
        consent: Arc::new(ConsentStore::new(root.join("state"))),
        credentials,
        web_download: |_, _| (403, vec![]),
        endpoint: server.uri(),
        toolset: Default::default(),
    }
}

#[tokio::test]
async fn credential_slots_import_times_and_masks_are_independent() -> Result {
    use NativeProvider::{DeepSeek, OpenAi};
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save("openai", &FAKE.into())?;
    let access = temporary(dir.path(), &server, vault.clone());
    assert!(access.has_key()?);
    assert_eq!(access.credential_status(OpenAi)?.imported_at, None);
    assert!(!access.credential_status(DeepSeek)?.available);
    access.save_validated(DeepSeek, &"other-test-value".into())?;
    assert!(access.credential_status(DeepSeek)?.imported_at.is_some());
    assert_eq!(access.credential_status(OpenAi)?.imported_at, None);
    let reopened = temporary(dir.path(), &server, vault.clone());
    let text = format!(r#""{FAKE} other-test-v\u0061lue""#);
    let masked = ievolve_store::redact::redact(&text, &reopened.current_key()?);
    assert_eq!(masked, r#""[REDACTED] [REDACTED]""#);
    reopened.save_validated(DeepSeek, &"replacement-value".into())?;
    assert_eq!(vault.get(NAME)?.expose_secret(), FAKE);
    reopened.remove_key()?;
    assert!(!reopened.has_key()?);
    assert!(reopened.credential_status(DeepSeek)?.available);
    assert_eq!(
        ievolve_store::redact::redact("replacement-value", &reopened.current_key()?),
        "[REDACTED]"
    );
    reopened.remove_provider_key(DeepSeek)?;
    assert_eq!(reopened.credential_status(DeepSeek)?.imported_at, None);
    assert!(reopened.consent.note_import("../arbitrary").is_err());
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

#[tokio::test]
async fn a_key_from_memory_replaces_the_saved_one_only_after_a_check() -> Result {
    const PREVIOUS: &str = "synthetic-previous";
    let dir = tempfile::tempdir()?;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &PREVIOUS.into())?;
    let server = MockServer::start().await;
    let access = temporary(dir.path(), &server, vault.clone());
    for invalid in ["", "two words", "line\nline", "\u{202e}"] {
        assert!(access.import_from(invalid.as_bytes()).await.is_err());
    }
    // Text that cannot be a key never reaches the provider.
    assert!(
        server
            .received_requests()
            .await
            .is_some_and(|r| r.is_empty())
    );
    for (status, saved) in [(401, PREVIOUS), (500, PREVIOUS), (200, FAKE)] {
        server.reset().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(
                ResponseTemplate::new(status)
                    .set_body_json(serde_json::json!({"data":[],"error":{"message":FAKE}})),
            )
            .mount(&server)
            .await;
        let result = access.import_from(format!("{FAKE}\r\n").as_bytes()).await;
        assert!(!format!("{result:?}").contains(FAKE));
        assert_eq!(result.is_ok(), status == 200);
        assert_eq!(vault.get(NAME)?.expose_secret(), saved);
    }
    assert!(access.has_key()?);
    access.remove_key()?;
    assert!(!access.has_key()? && access.remove_key().is_err());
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
    vault.save("deepseek", &"second-private-value".into())?;
    let access = temporary(dir.path(), &server, vault);
    access.set(&project, true)?;
    let client = access.provider(project, PriceTable::default(), |_| {})?;
    let mut req = request(&client)?;
    req.items.push(client.encode(NewInput::ToolResult {
        call_id: "test".into(),
        output: format!("{} second-private-value", marked_output()),
    })?);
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
    let sanitized = sanitize_request(&req, &access.current_key()?)?;
    assert!(!String::from_utf8_lossy(&requests[0].body).contains("second-private-value"));
    assert_eq!(
        requests[0].headers["authorization"],
        format!("Bearer {FAKE}")
    );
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
    assert!(saved.contains("wrong sum"));
    assert!(!saved.contains("second-private-value"));
    assert_scrubbed(&saved);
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
        .run_session(&project, None, "Hello", crate::DEFAULT_LIMITS, None, |_| {
            Ok(())
        })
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
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    for (usd_micros, expected) in [(1, 0usize), (35_000, 1)] {
        let server = MockServer::start().await;
        let access = temporary(temp.path(), &server, vault.clone());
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
            ..crate::DEFAULT_LIMITS
        };
        let err = access
            .run_session(&project, None, "Hello", limits, None, |_| Ok(()))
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
        .run_session(
            &project,
            None,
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
        assert_eq!(
            tools
                .iter()
                .filter_map(|t| t["name"].as_str())
                .collect::<Vec<_>>(),
            [
                "read",
                "search",
                "read_range",
                "search_scope",
                "shell",
                "process",
                "ask_user",
                "update_plan",
                "plan_status",
                "edit",
                "write",
                "run_check",
                "read_result",
                "delegate",
                "delegate_edit",
                "delegate_start",
                "delegate_status",
                "delegate_wait",
                "delegate_cancel"
            ]
        );
        assert!(tools.iter().all(|t| t["strict"] == true));
    }
    let replay = Replay::new(data)?;
    crate::question::replay_interactive(
        &replay,
        Default::default(),
        &project,
        "What is in input.txt? [REDACTED]",
        false,
        None,
        |_| Ok(()),
    )
    .await?;
    assert_eq!(replay.remaining()?, 0);
    Ok(())
}

#[tokio::test]
async fn journal_precedes_transport_and_resumes_the_exact_redacted_conversation() -> Result {
    use ievolve_core::AgentEvent;
    use serde_json::{Value, json};
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("repo");
    let other = dir.path().join("other");
    fs::create_dir(&project)?;
    fs::create_dir(&other)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = Arc::new(temporary(dir.path(), &server, vault.clone()));
    access.set(&project, true)?;
    let sid = Arc::new(Mutex::new(String::new()));
    let owner = sid.clone();
    let root = project.clone();
    let reader = access.clone();
    let observed = Arc::new(AtomicUsize::new(0));
    let check = observed.clone();
    Mock::given(method("POST")).and(path("/v1/responses")).respond_with(move|req:&wiremock::Request|{
        let index=check.load(Ordering::SeqCst);
        if let Ok(id)=owner.lock() && let Ok(saved)=reader.watch(&root,&id) && saved.get(index)==Some(&req.body){
            check.fetch_add(1,Ordering::SeqCst);
        }
        let response=json!({"type":"response.completed","response":{"output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":format!("Answer #1 {FAKE}")}]}],"usage":{"input_tokens":1200,"output_tokens":12}}});
        ResponseTemplate::new(200).set_body_string(format!("data: {response}\n\n"))
    }).mount(&server).await;
    access
        .run_session(
            &project,
            None,
            &format!("Remember {FAKE}"),
            crate::DEFAULT_LIMITS,
            Some(&dir.path().join("capture.json")),
            |event| {
                if let AgentEvent::Session { id } = event {
                    *sid.lock()
                        .map_err(|_| ievolve_core::RunError { code: "id".into() })? = id;
                }
                Ok(())
            },
        )
        .await?;
    assert_eq!(observed.load(Ordering::SeqCst), 1);
    let id = sid.lock().map_err(|_| "id")?.clone();
    let second = temporary(dir.path(), &server, vault);
    second.set(&project, false)?;
    assert_eq!(second.watch(&project, &id)?.len(), 1);
    assert!(second.watch(&other, &id).is_err());
    assert!(
        second
            .run_session(
                &project,
                Some(&id),
                "retry",
                crate::DEFAULT_LIMITS,
                None,
                |_| Ok(())
            )
            .await
            .is_err()
    );
    assert_eq!(server.received_requests().await.ok_or("log")?.len(), 1);
    second.set(&project, true)?;
    second
        .run_session(
            &project,
            Some(&id),
            "Follow up",
            crate::DEFAULT_LIMITS,
            None,
            |_| Ok(()),
        )
        .await?;
    assert_eq!(observed.load(Ordering::SeqCst), 2);
    let bodies = second.watch(&project, &id)?;
    let received = server.received_requests().await.ok_or("log")?;
    assert_eq!(
        bodies,
        received.into_iter().map(|r| r.body).collect::<Vec<_>>()
    );
    let first: Value = serde_json::from_slice(&bodies[0])?;
    let last: Value = serde_json::from_slice(&bodies[1])?;
    let input = last["input"].as_array().ok_or("input")?;
    assert_eq!(&input[..2], first["input"].as_array().ok_or("first")?);
    assert_eq!(input[1]["content"], "Remember [REDACTED]");
    assert_eq!(input[2]["content"][0]["text"], "Answer #1 [REDACTED]");
    assert!(
        input[3]["content"]
            .as_str()
            .is_some_and(|s| s.contains("Read-only mode"))
    );
    assert_eq!(input[4]["content"], "Follow up");
    assert_eq!(first["tools"], last["tools"]);
    check_no_secret(dir.path())?;
    Ok(())
}

#[tokio::test]
async fn replay_an_example_across_a_closed_and_reopened_journal() -> Result {
    use ievolve_core::{AgentEvent, ModelEvent};
    use ievolve_model::{Recording, Replay, openai::response_body};
    use ievolve_supervisor::Session;
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("project");
    fs::create_dir(&project)?;
    for file in ["cart.js", "cart.test.js", "package.json"] {
        let source = fs::read_to_string(fixtures.join("fixtures/js-cart").join(file))?;
        fs::write(project.join(file), source.replace("\r\n", "\n"))?;
    }
    let vault = FakeStore::default();
    let root = dir.path().join("state");
    let mut id = None;
    let mut bodies = Vec::new();
    for (part, goal, expected) in [
        (
            "first",
            "Read cart.test.js. In the test with two products what is the expected total in cents? Remember the label violet for this session. Reply only with the number.",
            "520",
        ),
        (
            "second",
            "Using our previous exchange, what label did I ask you to remember and what total did you find? Answer only as label | number.",
            "violet | 520",
        ),
    ] {
        let mut session = Session::open(&root, &vault, id.as_deref())?;
        id = Some(session.id().to_owned());
        let data = Recording::load(&fixtures.join(format!("replays/session-{part}.json")))?;
        let replay = Replay::new(data.clone())?;
        let mut answer = String::new();
        crate::question::drive(
            &replay,
            &project,
            session.history()?,
            goal,
            crate::DEFAULT_LIMITS,
            |event| {
                if let AgentEvent::Text(s) = event {
                    answer.push_str(&s);
                }
                Ok(())
            },
        )
        .await?;
        assert_eq!(answer, expected);
        assert_eq!(replay.remaining()?, 0);
        for turn in data.turns {
            let body = response_body(&turn.request)?;
            session.sent(&turn.request, &body)?;
            bodies.push(body);
            let items: Vec<_> = turn
                .events
                .into_iter()
                .filter_map(|e| match e {
                    ModelEvent::Item(item) => Some(item),
                    _ => None,
                })
                .collect();
            session.completed(&items)?;
        }
        assert_eq!(Session::observe(&root, &vault, session.id())?, bodies);
    }
    assert_eq!(bodies.len(), 4);
    Ok(())
}

#[tokio::test]
#[ignore = "requires the local command runner and a local process helper"]
async fn local_tools_stream_input_stop_and_reap_jobs() -> Result {
    use crate::{capture::RunLog, terminal::Commands};
    use ievolve_core::ToolCall;
    use ievolve_supervisor::Session;
    use serde_json::json;
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("work");
    fs::create_dir(&root)?;
    fs::write(root.join("test.txt"), "allowed")?;
    fs::write(root.join(".gitignore"), "ignored\n")?;
    fs::write(root.join("ignored"), "must never leave")?;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let session = Session::open(&temp.path().join("store"), &*vault, None)?;
    let log = RunLog {
        session: Arc::new(Mutex::new(session)),
        vault,
        example: None,
    };
    let commands = Arc::new(Commands::new(&root, log.clone())?);
    let tools = ievolve_tools::terminal(commands.clone())?;
    let call = |id: &str, name: &str, args: serde_json::Value| -> Result<ToolCall> {
        Ok(ToolCall {
            call_id: id.into(),
            name: name.into(),
            arguments: serde_json::value::to_raw_value(&args)?,
        })
    };
    let read = call(
        "1",
        "shell",
        json!({"command":"cat test.txt && test ! -e ignored && echo staged >test.txt && grep -qx staged test.txt","background":false}),
    )?;
    let out = tools[0].run(&read).await?;
    assert!(out.ok && out.output.contains("allowed"), "{out:?}");
    assert_eq!(fs::read_to_string(root.join("test.txt"))?, "allowed");
    let launch = call(
        "2",
        "shell",
        json!({"command":"read msg && echo received:$msg && sleep 30","background":true}),
    )?;
    let started = tools[0].run(&launch).await?;
    assert!(started.ok, "{started:?}");
    let info: serde_json::Value = serde_json::from_str(&started.output)?;
    let id = info["id"].as_str().ok_or("no handle")?;
    let process = |n: &str, action: &str, input: &str| {
        call(n, "process", json!({"id":id,"action":action,"input":input}))
    };
    assert!(tools[1].run(&process("3", "send", "hello\n")?).await?.ok);
    let mut collected = String::new();
    for i in 0..80 {
        let result = tools[1]
            .run(&process(&format!("poll{i}"), "read", "")?)
            .await?;
        assert!(result.ok);
        collected.push_str(&result.output);
        if collected.contains("received:hello") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(collected.matches("received:hello").count(), 1);
    assert!(
        !tools[1]
            .run(&process("4", "read", "")?)
            .await?
            .output
            .contains("received:hello")
    );
    assert!(tools[1].run(&process("5", "stop", "")?).await?.ok);
    assert!(!tools[1].run(&process("6", "read", "")?).await?.ok);
    let abandoned = call(
        "7",
        "shell",
        json!({"command":"sleep 30","background":true}),
    )?;
    assert!(tools[0].run(&abandoned).await?.ok);
    commands.shutdown()?;
    assert!(
        log.session
            .lock()
            .map_err(|_| "session")?
            .pending_command()
            .is_none()
    );
    Ok(())
}

pub(crate) fn answer_with_calls(items: serde_json::Value) -> ResponseTemplate {
    let body = serde_json::json!({"type":"response.completed","response":{"output":items,"usage":{"input_tokens":1200,"output_tokens":40}}});
    ResponseTemplate::new(200).set_body_string(format!("data: {body}\n\n"))
}

#[tokio::test]
async fn plan_must_be_seen_before_continuing_with_the_same_tools() -> Result {
    use crate::{PermissionMode::*, SessionOptions, User};
    use ievolve_core::{AgentEvent, RunError};
    use serde_json::json;
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("work");
    fs::create_dir(&root)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&root, true)?;
    let answer = |s: &str| json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":s}]}]);
    let calls = json!([
        {"type":"function_call","call_id":"plan","name":"update_plan","arguments":r#"{"steps":["Inspect tests"]}"#},
        {"type":"function_call","call_id":"ask","name":"ask_user","arguments":r#"{"question":"Which tests?","options":[]}"#}
    ]);
    for response in [calls, answer("Inspect tests first."), answer("Started.")] {
        Mock::given(method("POST"))
            .and(path("/v1/responses"))
            .respond_with(answer_with_calls(response))
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    let mut events = Vec::new();
    access
        .run(
            &root,
            "Plan the work",
            SessionOptions {
                id: None,
                limits: crate::DEFAULT_LIMITS,
                record: None,
                mode: Auto,
                writes: crate::Writes::Disabled,
                checks: vec![],
                remove_checks: vec![],
                plan: true,
                approve_plan: false,
                user: None,
            },
            |event| {
                events.push(event);
                Ok(())
            },
        )
        .await?;
    let Some(AgentEvent::Session { id }) = events.first() else {
        return Err("missing session".into());
    };
    assert!(events.contains(&AgentEvent::Plan(vec!["Inspect tests".into()])));
    assert!(
        events
            .iter()
            .any(|e| matches!(e,AgentEvent::Question{question,..} if question=="Which tests?"))
    );
    struct Confirm;
    impl User for Confirm {
        fn approve(
            &self,
            event: &AgentEvent,
            _: crate::Offer<'_>,
        ) -> std::result::Result<Option<crate::ApprovalReply>, RunError> {
            assert!(
                matches!(event,AgentEvent::ApprovalRequested{request,..} if request.contains("Inspect tests first."))
            );
            Ok(Some(crate::ApprovalReply::Once))
        }
    }
    let request = |user| SessionOptions {
        id: Some(id.as_str()),
        limits: crate::DEFAULT_LIMITS,
        record: None,
        mode: Ask,
        writes: crate::Writes::Disabled,
        checks: vec![],
        remove_checks: vec![],
        plan: false,
        approve_plan: true,
        user,
    };
    assert!(
        access
            .run(&root, "start", request(None), |_| Ok(()))
            .await
            .is_err()
    );
    assert_eq!(access.watch(&root, id)?.len(), 2);
    access
        .run(&root, "start", request(Some(&Confirm)), |_| Ok(()))
        .await?;
    assert!(
        access
            .run(&root, "again", request(Some(&Confirm)), |_| Ok(()))
            .await
            .is_err()
    );
    let requests = access
        .watch(&root, id)?
        .into_iter()
        .map(|b| serde_json::from_slice::<serde_json::Value>(&b))
        .collect::<serde_json::Result<Vec<_>>>()?;
    assert_eq!(requests.len(), 3);
    assert!(requests.iter().all(|r| r["tools"] == requests[0]["tools"]));
    assert!(
        requests[0]["tools"]
            .as_array()
            .ok_or("tools")?
            .iter()
            .any(|tool| tool["name"] == "read_range")
    );
    assert!(
        requests[1]["input"]
            .to_string()
            .contains("No user is available")
    );
    assert!(
        requests[2]["input"]
            .to_string()
            .contains("Inspect tests first.")
    );
    Ok(())
}

mod changes;
mod context;
mod control;
mod egress;
mod gate;
pub(crate) mod interface;
mod launch;
#[cfg(feature = "learning")]
pub(crate) use interface::replay_responses;
#[cfg(all(feature = "learning", feature = "live"))]
pub(crate) use practice::example_provider;
mod kills;
mod real_task;
mod recovery;
mod switching;
mod typed;
