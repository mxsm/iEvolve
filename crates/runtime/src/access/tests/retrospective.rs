use super::*;
use crate::background::{Round, model};
use ievolve_evolve::{Control, Progress};
use ievolve_store::{Store, evidence::Kind};
use serde_json::json;

const GAP: &str =
    "cart.js missed the empty cart case because the tests only covered positive quantities.";

fn setup(dir: &Path, server: &MockServer) -> Result<(CloudAccess, PathBuf)> {
    let project = super::background_model::cart(dir)?;
    let access = temporary(dir, server, Arc::new(FakeStore::default()));
    let root = access.consent.state_root(&project, true)?;
    let store = Store::open_in(&root, &*access.credentials)?;
    store.set_collection(true)?;
    store.queue_control(Control::Enable)?;
    let session = store.create_session()?;
    store.collect(&session, 1, Kind::Correction, GAP, &"".into())?;
    Ok((access, project))
}

#[tokio::test]
async fn one_tool_free_retrospective_is_kept_across_restarts() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project) = setup(temp.path(), &server)?;
    access.credentials.save(NAME, &FAKE.into())?;
    access.set(&project, true)?;
    let queue = access.background(&project)?;
    queue.control(Control::AllowCloud)?;
    let answer =
        json!({"cause":"No regression test for the empty list.","quotes":[{"id":1,"quote":GAP}]});
    Mock::given(method("POST"))
        .respond_with(answer_with_calls(json!([{
            "type":"message","role":"assistant",
            "content":[{"type":"output_text","text":answer.to_string()}]
        }])))
        .expect(1)
        .mount(&server)
        .await;
    let guard = access.consent.foreground()?;
    assert_eq!(
        access
            .round(&project, Round::Retrospect, None, || panic!("busy"))
            .await?,
        Progress::Busy
    );
    drop(guard);
    assert_eq!(
        access
            .round(&project, Round::Retrospect, None, || false)
            .await?,
        Progress::Advanced
    );
    assert_eq!(queue.status()?.spent_micros, 140);
    assert_eq!(
        access
            .round(&project, Round::Retrospect, None, || panic!("duplicate"))
            .await?,
        Progress::Empty
    );
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body)?;
    assert!(body["tools"].is_null() || body["tools"] == json!([]));
    assert!(body.to_string().contains(GAP));
    let reports = access.retrospectives(&project)?;
    assert_eq!(reports.len(), 1);
    assert!(!reports[0].guess);
    assert_eq!(reports[0].quotes[0].quote, GAP);
    let other = temp.path().join("second");
    fs::create_dir(&other)?;
    assert!(access.retrospectives(&other)?.is_empty());
    assert!(access.project_store(&project)?.entries()?.is_empty());
    Ok(())
}

#[tokio::test]
async fn unsupported_findings_are_guesses_and_the_model_cannot_publish() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let replies = [
        json!({"cause":"Unexplained.","quotes":[]}),
        json!({"cause":"Unexplained.","quotes":[{"id":1,"quote":GAP}],"approved":true}),
        json!({"cause":"Unexplained.","quotes":[{"id":22,"quote":GAP}]}),
    ];
    for (i, answer) in replies.into_iter().enumerate() {
        let dir = temp.path().join(i.to_string());
        fs::create_dir(&dir)?;
        let (access, project) = setup(&dir, &server)?;
        access.credentials.save(NAME, &FAKE.into())?;
        access.set(&project, true)?;
        access.background(&project)?.control(Control::AllowCloud)?;
        Mock::given(method("POST")).respond_with(answer_with_calls(json!([{
            "type":"message","role":"assistant","content":[{"type":"output_text","text":answer.to_string()}]
        }]))).expect(1).mount(&server).await;
        assert_eq!(
            access
                .round(&project, Round::Retrospect, None, || false)
                .await?,
            Progress::Advanced
        );
        let reports = access.retrospectives(&project)?;
        assert_eq!(reports.len(), 1);
        assert!(reports[0].guess);
        assert!(reports[0].quotes.is_empty());
        server.verify().await;
        server.reset().await;
    }
    Ok(())
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "Requires local Ollama and a new file for the cart fixture recording"]
async fn record_cart_retrospective() -> Result {
    let path =
        std::env::var_os("IEVOLVE_TEST_RETROSPECTIVE_RECORD").ok_or("missing output path")?;
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project) = setup(temp.path(), &server)?;
    let state = access.retrospect(&project, Some(Path::new(&path))).await?;
    assert_eq!(state, Progress::Advanced);
    let reports = access.retrospectives(&project)?;
    assert_eq!(reports.len(), 1);
    assert!(!reports[0].guess);
    Ok(())
}

#[tokio::test]
async fn replay_cart_retrospective() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project) = setup(temp.path(), &server)?;
    let store = access.project_store(&project)?;
    let job = store.schedule_review()?.ok_or("review")?;
    let page = store.review_page(&job, false)?;
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/retrospective-cart.json");
    let replay = ievolve_model::Replay::new(ievolve_model::Recording::load(&path)?)?;
    let request = ModelRequest {
        model: crate::LOCAL_MODEL.into(),
        effort: "none".into(),
        tools: [].into(),
        items: vec![ievolve_model::encode(NewInput::User(page.prompt()?))?],
        max_output_tokens: 1024,
    };
    let (message, _) = model::complete(&replay, &request).await?;
    let answer = model::output(&message)?;
    assert_eq!(replay.remaining()?, 0);
    assert!(store.save_review(page, crate::background::finding(&answer))?);
    let reports = store.reviews()?;
    assert_eq!(reports.len(), 1);
    assert!(!reports[0].guess);
    assert!(
        reports[0]
            .quotes
            .iter()
            .all(|q| q.id == 1 && GAP.contains(&q.quote))
    );
    crate::pack::offers::prepare(&store)?;
    let offers = crate::pack::offers::checked(&store)?;
    assert_eq!(offers.len(), 1);
    let proposal = &offers[0].proposal;
    assert_eq!(proposal.path, "cart.js");
    let pack = proposal.validate()?;
    assert_eq!(pack.check_count(), 0);
    assert!(pack.cases().iter().any(|case| !case.applies));
    assert!(!project.join("SKILL.md").exists());
    Ok(())
}
