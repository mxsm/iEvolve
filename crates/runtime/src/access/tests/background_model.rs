use super::*;
use crate::background::model;

async fn generate(
    access: &CloudAccess,
    project: &Path,
    job: &Job,
    provider: Provider,
    prompt: &str,
    record: Option<&Path>,
) -> std::result::Result<(String, u64), ievolve_store::StoreError> {
    let source = model::Guard {
        root: access
            .consent
            .state_root(project, false)
            .map_err(|_| ievolve_store::StoreError::InvalidQueue)?,
        authorized: Arc::default(),
        matches: Box::new(|_, _, _, _| Ok(true)),
    };
    model::generate(access, project, job, provider, prompt, record, source)
        .await
        .map_err(|_| ievolve_store::StoreError::InvalidQueue)
}
use ievolve_evolve::{CLOUD_MODEL, Control, Job, Kind, Provider};
use serde_json::json;

const CLOUD: Provider = Provider::Cloud {
    model: CLOUD_MODEL,
    max_micros: 10_000,
};

fn fixture(dir: &Path, server: &MockServer) -> Result<(CloudAccess, Job)> {
    let project = dir.join("project");
    fs::create_dir(&project)?;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(dir, server, vault);
    access.set(&project, true)?;
    let queue = access.background(&project)?;
    queue.control(Control::Enable)?;
    queue.control(Control::AllowCloud)?;
    let root = access.consent.state_root(&project, false)?;
    ievolve_store::Store::open_in(&root, &*access.credentials)?.set_collection(true)?;
    queue.enqueue("sample", Kind::Consolidate, 0)?;
    let job = queue.status()?.pending.pop().ok_or("missing job")?;
    Ok((access, job))
}

#[tokio::test]
async fn one_background_request_is_tool_free_metered_and_recorded_after_redaction() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, job) = fixture(temp.path(), &server)?;
    let project = temp.path().join("project");
    let path = temp.path().join("example.json");
    Mock::given(method("POST"))
        .and(wiremock::matchers::path("/v1/responses"))
        .respond_with(answer_with_calls(json!([{
            "id":"private-id","type":"message","role":"assistant",
            "content":[{"type":"output_text","text":"one suggestion"}]
        }])))
        .expect(1)
        .mount(&server)
        .await;
    let prompt = format!("Summarize the sample. {FAKE}");
    let (text, used) = generate(&access, &project, &job, CLOUD, &prompt, Some(&path)).await?;
    assert_eq!(text, "one suggestion");
    assert_eq!(used, 140);
    let data = fs::read_to_string(&path)?;
    assert!(!data.contains(FAKE) && !data.contains("private-id"));
    let trace = ievolve_model::Recording::load(&path)?;
    assert_eq!(trace.turns.len(), 1);
    let request = &trace.turns[0].request;
    assert_eq!(request.model, CLOUD_MODEL);
    assert_eq!(request.max_output_tokens, 4096);
    assert!(request.tools.is_empty());
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), 1);
    assert!(sent[0].body == ievolve_model::openai::response_body(request)?);
    Ok(())
}

#[tokio::test]
async fn a_stale_job_invalid_recording_or_revoked_grant_stops_before_dispatch() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, job) = fixture(temp.path(), &server)?;
    let project = temp.path().join("project");
    let queue = access.background(&project)?;
    let blocked = || generate(&access, &project, &job, CLOUD, "sample", None);
    let root = access.consent.state_root(&project, false)?;
    let collection =
        |allow| ievolve_store::Store::open_in(&root, &*access.credentials)?.set_collection(allow);
    collection(false)?;
    assert!(blocked().await.is_err());
    collection(true)?;
    let path = project.join("invalid");
    assert!(
        generate(&access, &project, &job, CLOUD, "sample", Some(&path))
            .await
            .is_err()
    );
    assert!(!path.exists());
    for invalid in [
        Provider::Cloud {
            model: CLOUD_MODEL,
            max_micros: 1,
        },
        Provider::Cloud {
            model: "gpt-6.1-terra",
            max_micros: 10_000,
        },
    ] {
        assert!(
            generate(&access, &project, &job, invalid, "sample", None)
                .await
                .is_err()
        );
    }
    let task = access.consent.foreground()?;
    assert!(blocked().await.is_err());
    drop(task);
    queue.control(Control::Pause)?;
    assert!(blocked().await.is_err());
    queue.control(Control::Resume)?;
    queue.control(Control::RevokeCloud)?;
    assert!(blocked().await.is_err());
    queue.control(Control::AllowCloud)?;
    access.set(&project, false)?;
    assert!(blocked().await.is_err());
    access.set(&project, true)?;
    queue.control(Control::Clear)?;
    queue.enqueue("different", Kind::Consolidate, 0)?;
    assert!(blocked().await.is_err());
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
async fn retryable_errors_and_truncated_responses_cannot_send_a_second_request() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, job) = fixture(temp.path(), &server)?;
    let project = temp.path().join("project");
    let incomplete = json!({"type":"response.incomplete","response":{
        "status":"incomplete","incomplete_details":{"reason":"max_output_tokens"},
        "usage":{"input_tokens":100,"output_tokens":1024}
    }});
    for reply in [
        ResponseTemplate::new(503).insert_header("retry-after-ms", "0"),
        ResponseTemplate::new(200).set_body_string(format!("data: {incomplete}\n\n")),
        answer_with_calls(json!([{
            "type":"function_call","name":"read","call_id":"r","arguments":"{}"
        }])),
    ] {
        Mock::given(method("POST"))
            .respond_with(reply)
            .expect(1)
            .mount(&server)
            .await;
        assert!(
            generate(&access, &project, &job, CLOUD, "sample", None)
                .await
                .is_err()
        );
        server.verify().await;
        server.reset().await;
    }
    Ok(())
}

#[tokio::test]
async fn a_failing_job_costs_little_and_lets_other_work_through() -> Result {
    use crate::background::Round;
    use ievolve_evolve::{Progress, Reason};
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let project = cart(temp.path())?;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&project, true)?;
    example(&access, &project)?;
    let queue = access.background(&project)?;
    queue.control(Control::AllowCloud)?;
    // One idle tick, as the worker of the terminal runs it.
    let tick = async || -> Result<Vec<Progress>> {
        let mut seen = vec![
            access
                .round(&project, Round::Retrospect, None, || false)
                .await?,
        ];
        if seen == [Progress::Empty] {
            let round = Round::Consolidate(true);
            seen.push(access.round(&project, round, None, || false).await?);
        }
        Ok(seen)
    };
    let incomplete = json!({"type":"response.incomplete","response":{
        "status":"incomplete","incomplete_details":{"reason":"max_output_tokens"},
        "usage":{"input_tokens":900,"output_tokens":1024}
    }});
    for (reply, reason) in [
        (
            ResponseTemplate::new(200).set_body_string(format!("data: {incomplete}\n\n")),
            Reason::UnusableReply,
        ),
        (
            ResponseTemplate::new(503).insert_header("retry-after-ms", "0"),
            Reason::NoReply,
        ),
    ] {
        server.reset().await;
        Mock::given(method("POST"))
            .respond_with(reply)
            .expect(1)
            .mount(&server)
            .await;
        // The review fails first. The next tick goes on with the memory round.
        assert!(tick().await?.contains(&Progress::Failed));
        assert_eq!(queue.status()?.failures[0].reason, reason);
        server.verify().await;
    }
    server.reset().await;
    for _ in 0..50 {
        assert_eq!(tick().await?, [Progress::Empty, Progress::Empty]);
    }
    assert!(server.received_requests().await.ok_or("log")?.is_empty());
    let status = queue.status()?;
    assert_eq!(status.spent_micros, 20_000);
    assert_eq!((status.pending.len(), status.failures.len()), (2, 2));
    assert!(status.failures.iter().all(|f| f.retry_at.is_some()));
    Ok(())
}

fn example(access: &CloudAccess, project: &Path) -> Result {
    let root = access.consent.state_root(project, true)?;
    let store = ievolve_store::Store::open_in(&root, &*access.credentials)?;
    store.queue_control(Control::Enable)?;
    store.set_collection(true)?;
    let session = store.create_session()?;
    store.collect(
        &session,
        1,
        ievolve_store::evidence::Kind::Correction,
        "Keep amounts in cents.",
        &"".into(),
    )?;
    Ok(())
}

#[tokio::test]
async fn no_new_evidence_means_no_probe_or_request() -> Result {
    use ievolve_evolve::Progress::*;
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("cart");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let idle = || access.organize(&project, false, None, || panic!("unexpected probe"));
    assert_eq!(idle().await?, Off);
    access.set(&project, true)?;
    example(&access, &project)?;
    access.background(&project)?.control(Control::AllowCloud)?;
    assert_eq!(idle().await?, Empty);
    let reply = r#"[{"action":"add","draft":{"topic":"Billing","text":"Keep amounts in cents.","scope":"project","cues":["currency"]},"quotes":[{"id":1,"quote":"Keep amounts in cents."}]},{"nonsense":1}]"#;
    Mock::given(method("POST"))
        .respond_with(answer_with_calls(json!([{
            "type":"message","role":"assistant",
            "content":[{"type":"output_text","text":reply}]
        }])))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        access.organize(&project, true, None, || false).await?,
        Advanced
    );
    assert_eq!(
        access
            .organize(&project, true, None, || panic!("repeated probe"))
            .await?,
        Empty
    );
    assert_eq!(idle().await?, Empty);
    let root = access.consent.state_root(&project, false)?;
    let store = ievolve_store::Store::open_in(&root, &*access.credentials)?;
    assert_eq!(store.candidates()?.len(), 1);
    assert!(store.entries()?.is_empty());
    Ok(())
}

#[tokio::test]
async fn a_round_takes_one_bounded_step_at_a_time_until_all_topics_are_covered() -> Result {
    use ievolve_evolve::Progress;
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let project = cart(temp.path())?;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&project, true)?;
    example(&access, &project)?;
    let root = access.consent.state_root(&project, false)?;
    {
        let store = ievolve_store::Store::open_in(&root, &*access.credentials)?;
        let kind = ievolve_store::evidence::Kind::Correction;
        let session = store.create_session()?;
        store.collect(&session, 1, kind, "Sign release tags.", &"".into())?;
    }
    let queue = access.background(&project)?;
    queue.control(Control::AllowCloud)?;
    for (step, (topic, text)) in [
        ("Billing", "Keep amounts in cents."),
        ("Releases", "Sign release tags."),
    ]
    .into_iter()
    .enumerate()
    {
        server.reset().await;
        let reply = json!([{"action":"add","draft":{"topic":topic,"text":text,"scope":"project",
            "cues":["rule"]},"quotes":[{"id":step + 1,"quote":text}]}]);
        Mock::given(method("POST"))
            .respond_with(answer_with_calls(json!([{
                "type":"message","role":"assistant",
                "content":[{"type":"output_text","text":reply.to_string()}]
            }])))
            .expect(1)
            .mount(&server)
            .await;
        assert_eq!(
            access.organize(&project, true, None, || false).await?,
            Progress::Advanced
        );
        // A manual request goes on while the round has evidence left.
        assert_eq!(access.round_open(&project)?, step == 0);
        server.verify().await;
    }
    let idle = access.organize(&project, true, None, || panic!("nothing left"));
    assert_eq!(idle.await?, Progress::Empty);
    let store = ievolve_store::Store::open_in(&root, &*access.credentials)?;
    let batches = store
        .candidates()?
        .iter()
        .map(|c| c.batch)
        .collect::<Vec<_>>();
    assert_eq!(batches.len(), 2);
    assert_eq!(batches[0], batches[1]);
    Ok(())
}

#[tokio::test]
async fn the_largest_escaped_page_still_fits_the_reserved_maximum() -> Result {
    use crate::background::Round;
    use ievolve_evolve::Progress;
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let project = cart(temp.path())?;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&project, true)?;
    example(&access, &project)?;
    let root = access.consent.state_root(&project, false)?;
    {
        let store = ievolve_store::Store::open_in(&root, &*access.credentials)?;
        store.allow_new_memory(true)?;
        for i in 0..40 {
            let draft = ievolve_store::memory::Draft {
                topic: format!("Quotes {i}"),
                text: "\"\\".repeat(200),
                scope: "project".into(),
                cues: vec!["\"".into()],
            };
            store.remember(draft, &"".into())?;
            let session = store.create_session()?;
            let kind = ievolve_store::evidence::Kind::Correction;
            store.collect(&session, 1, kind, &"\"\\\n\t".repeat(2000), &"".into())?;
        }
    }
    access.background(&project)?.control(Control::AllowCloud)?;
    Mock::given(method("POST"))
        .respond_with(answer_with_calls(json!([{
            "type":"message","role":"assistant",
            "content":[{"type":"output_text","text":"[]"}]
        }])))
        .expect(2)
        .mount(&server)
        .await;
    for round in [Round::Retrospect, Round::Consolidate(true)] {
        let progress = access.round(&project, round, None, || false).await?;
        assert_eq!(progress, Progress::Advanced);
    }
    let sent = server.received_requests().await.ok_or("requests")?;
    let largest = sent.iter().map(|r| r.body.len()).max().ok_or("none")?;
    assert!((40_000..62_000).contains(&largest), "{largest}");
    Ok(())
}

pub(super) fn cart(dir: &Path) -> Result<PathBuf> {
    let project = dir.join("cart");
    fs::create_dir(&project)?;
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/js-cart");
    for file in ["cart.js", "cart.test.js", "package.json"] {
        fs::copy(fixture.join(file), project.join(file))?;
    }
    Ok(project)
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "Requires the local Ollama model and a new output file for the example recording"]
async fn record_local_cart_consolidation() -> Result {
    let path =
        std::env::var_os("IEVOLVE_TEST_CONSOLIDATION_RECORD").ok_or("missing output path")?;
    let temp = tempfile::tempdir()?;
    let project = cart(temp.path())?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    example(&access, &project)?;
    let state = access
        .consolidate(&project, true, Some(Path::new(&path)))
        .await?;
    assert_eq!(state, ievolve_evolve::Progress::Advanced);
    let root = access.consent.state_root(&project, false)?;
    let store = ievolve_store::Store::open_in(&root, &*access.credentials)?;
    assert!(store.entries()?.is_empty());
    assert_eq!(store.candidates()?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn replay_local_cart_consolidation() -> Result {
    let temp = tempfile::tempdir()?;
    let project = cart(temp.path())?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    example(&access, &project)?;
    let root = access.consent.state_root(&project, false)?;
    let store = ievolve_store::Store::open_in(&root, &*access.credentials)?;
    let job = store.schedule_consolidation(true)?.ok_or("missing job")?;
    let page = store.page(&job, false)?;
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/consolidate-cart.json");
    let replay = ievolve_model::Replay::new(ievolve_model::Recording::load(&path)?)?;
    let request = ModelRequest {
        model: crate::LOCAL_MODEL.into(),
        effort: "none".into(),
        tools: [].into(),
        items: vec![ievolve_model::encode(NewInput::User(page.prompt()?))?],
        max_output_tokens: 1024,
    };
    let (message, _) = crate::background::model::complete(&replay, &request).await?;
    let plans = crate::background::suggestions(&crate::background::model::output(&message)?);
    assert_eq!(replay.remaining()?, 0);
    assert!(store.save_page(page, plans, &"".into())?);
    assert!(store.entries()?.is_empty());
    assert_eq!(store.candidates()?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn a_missing_credential_cannot_use_up_the_daily_allowance() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    let project = cart(temp.path())?;
    access.set(&project, true)?;
    example(&access, &project)?;
    let queue = access.background(&project)?;
    queue.control(Control::AllowCloud)?;
    assert!(
        access
            .organize(&project, true, None, || false)
            .await
            .is_err()
    );
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    assert_eq!(queue.status()?.spent_micros, 0);
    assert_eq!(queue.status()?.pending.len(), 1);
    Ok(())
}

#[tokio::test]
async fn closing_access_to_a_prompt_source_blocks_dispatch() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let project = cart(temp.path())?;
    access.set(&project, true)?;
    example(&access, &project)?;
    access.background(&project)?.control(Control::AllowCloud)?;
    let root = access.consent.state_root(&project, false)?;
    let store = ievolve_store::Store::open_in(&root, &*access.credentials)?;
    store.allow_new_memory(true)?;
    let id = store.remember(
        ievolve_store::memory::Draft {
            topic: "Limits".into(),
            text: "Round up.".into(),
            scope: "project".into(),
            cues: vec!["round".into()],
        },
        &"".into(),
    )?;
    let job = store.schedule_consolidation(true)?.ok_or("job")?;
    let prompt = store.page(&job, true)?.prompt()?;
    assert!(prompt.contains("Round up."));
    store.memory_local(id)?;
    drop(store);
    let source = model::Guard {
        root,
        authorized: Arc::default(),
        matches: Box::new(|store, job, cloud, prompt| {
            Ok(store.page(job, cloud)?.prompt()? == prompt)
        }),
    };
    assert!(
        model::generate(&access, &project, &job, CLOUD, &prompt, None, source)
            .await
            .is_err()
    );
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
async fn legacy_provider_grant_does_not_authorize_memory_consolidation() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, job) = fixture(temp.path(), &server)?;
    let project = temp.path().join("project");
    let file = fs::read_dir(temp.path().join("state/consent"))?
        .next()
        .ok_or("missing consent")??
        .path();
    let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&file)?)?;
    value["memory"] = false.into();
    fs::write(file, serde_json::to_vec(&value)?)?;
    assert!(access.consent.allowed(&project)?);
    assert!(!access.consent.memory_allowed(&project)?);
    assert!(
        generate(&access, &project, &job, CLOUD, "example", None)
            .await
            .is_err()
    );
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    Ok(())
}
