use super::proposals::{commit, stage};
use super::*;
use crate::background::Round;
use ievolve_evolve::{Control, DAILY_MICROS, Progress};
use ievolve_store::practice::Verdict;
use serde_json::json;
use std::collections::BTreeMap;

pub(super) fn snapshot(root: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        if path.is_dir() {
            files.extend(snapshot(&path)?);
        } else {
            files.insert(path.clone(), fs::read(&path)?);
        }
    }
    Ok(files)
}

fn example(dir: &Path, server: &MockServer) -> Result<(CloudAccess, PathBuf)> {
    let access = temporary(dir, server, Arc::new(FakeStore::default()));
    let project = super::background_model::cart(dir)?;
    stage(
        &access,
        &project,
        "cart.js missed the empty cart case.",
        true,
    )?;
    commit(
        &project,
        "cart.js",
        &fs::read_to_string(project.join("cart.js"))?,
    )?;
    fs::create_dir(project.join("holdout"))?;
    fs::write(
        project.join("holdout/final.js"),
        "private evaluation canary",
    )?;
    fs::write(project.join("untracked.txt"), [0, 255, 1])?;
    Ok((access, project))
}

fn cloud(access: &CloudAccess, project: &Path) -> Result {
    access.credentials.save(NAME, &FAKE.into())?;
    access.set(project, true)?;
    access.background(project)?.control(Control::AllowCloud)?;
    Ok(())
}

#[tokio::test]
async fn history_and_budget_stop_practice_before_inference() -> Result {
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project) = example(tmp.path(), &server)?;
    cloud(&access, &project)?;
    let queue = access.background(&project)?;
    assert!(access.proposals(&project)?.is_empty());
    let day = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs()
        / 86400;
    {
        let mut worker = access.consent.worker()?;
        assert!(worker.reserve(day, DAILY_MICROS, DAILY_MICROS)?);
        worker.settle(DAILY_MICROS)?;
    }
    assert_eq!(
        access
            .round(&project, Round::Practice, None, || false)
            .await?,
        Progress::Limit
    );
    assert_eq!(queue.status()?.pending.len(), 1);
    assert_eq!(queue.status()?.spent_micros, DAILY_MICROS);
    assert!(access.pack_history(&project)?[0].practice.is_none());
    queue.control(Control::Clear)?;
    assert_eq!(
        access
            .round(&project, Round::Practice, None, || panic!("cleared"))
            .await?,
        Progress::Empty
    );
    let other = tmp.path().join("unmatched");
    fs::create_dir(&other)?;
    stage(&access, &other, "cart.js needs coverage.", true)?;
    commit(&other, "unrelated.js", "return true;")?;
    assert_eq!(
        access
            .round(&other, Round::Practice, None, || panic!("no matches"))
            .await?,
        Progress::Empty
    );
    assert!(access.background(&other)?.status()?.pending.is_empty());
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
async fn a_failed_practice_is_reported_once_and_never_offered() -> Result {
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project) = example(tmp.path(), &server)?;
    cloud(&access, &project)?;
    let before = snapshot(&project)?;
    Mock::given(method("POST")).respond_with(answer_with_calls(json!([{
        "type":"message","role":"assistant","content":[{"type":"output_text","text":r#"{"test":"file_is_present","before":"passed","after":"passed","approve":true}"#}]
    }]))).expect(1).mount(&server).await;
    assert_eq!(
        access
            .round(&project, Round::Practice, None, || false)
            .await?,
        Progress::Advanced
    );
    assert_eq!(access.background(&project)?.status()?.spent_micros, 140);
    assert_eq!(
        access.pack_history(&project)?[0].practice,
        Some(Verdict::EvidenceMismatch)
    );
    assert!(access.proposals(&project)?.is_empty());
    assert!(access.reject_proposal(&project, 1, "invalid").is_err());
    assert_eq!(
        access
            .round(&project, Round::Practice, None, || panic!("retired"))
            .await?,
        Progress::Empty
    );
    assert_eq!(snapshot(&project)?, before);
    let body = server
        .received_requests()
        .await
        .ok_or("requests")?
        .pop()
        .ok_or("missing")?
        .body;
    let sent = std::str::from_utf8(&body)?;
    assert!(sent.contains("restores_final_line"));
    for forbidden in [
        "private evaluation canary",
        "holdout",
        "untracked.txt",
        "other/cart.js",
        "function ",
        "module.exports",
    ] {
        assert!(!sent.contains(forbidden));
    }
    Ok(())
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "Needs the local model and a fresh example recording path"]
async fn record_cart_practice() -> Result {
    let path = std::env::var_os("IEVOLVE_TEST_PRACTICE_RECORD").ok_or("recording path")?;
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project) = example(tmp.path(), &server)?;
    let before = snapshot(&project)?;
    assert_eq!(
        access.practice(&project, Some(Path::new(&path))).await?,
        Progress::Advanced
    );
    assert_eq!(snapshot(&project)?, before);
    assert_eq!(access.background(&project)?.status()?.spent_micros, 0);
    let verdict = access.pack_history(&project)?[0]
        .practice
        .ok_or("missing verdict")?;
    eprintln!("Practice result {verdict:?}");
    assert_eq!(
        access.proposals(&project)?.len(),
        usize::from(verdict == Verdict::Passed)
    );
    Ok(())
}
#[tokio::test]
async fn interrupted_dispatch_is_charged_once_and_hidden() -> Result {
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project) = example(tmp.path(), &server)?;
    cloud(&access, &project)?;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        access
            .round(&project, Round::Practice, None, || false)
            .await?,
        Progress::Advanced
    );
    assert_eq!(access.background(&project)?.status()?.spent_micros, 10000);
    assert_eq!(
        access.pack_history(&project)?[0].practice,
        Some(Verdict::Interrupted)
    );
    assert!(access.proposals(&project)?.is_empty());
    assert_eq!(
        access
            .round(&project, Round::Practice, None, || panic!("retired"))
            .await?,
        Progress::Empty
    );
    Ok(())
}

#[tokio::test]
async fn unsafe_copy_stops_without_sending_or_spending() -> Result {
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project) = example(tmp.path(), &server)?;
    cloud(&access, &project)?;
    fs::hard_link(project.join("cart.js"), project.join("holdout/alias.js"))?;
    let before = snapshot(&project)?;
    assert_eq!(
        access
            .round(&project, Round::Practice, None, || false)
            .await?,
        Progress::Advanced
    );
    assert_eq!(
        access.pack_history(&project)?[0].practice,
        Some(Verdict::Unavailable)
    );
    assert!(access.proposals(&project)?.is_empty());
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    assert_eq!(access.background(&project)?.status()?.spent_micros, 0);
    assert_eq!(snapshot(&project)?, before);
    Ok(())
}

#[tokio::test]
async fn same_name_without_a_bound_offer_never_dispatches() -> Result {
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project) = example(tmp.path(), &server)?;
    cloud(&access, &project)?;
    let queue = access.background(&project)?;
    queue.enqueue("practice-1", ievolve_evolve::Kind::Practice, -1)?;
    assert_eq!(
        access
            .round(&project, Round::Practice, None, || panic!("unbound job"))
            .await?,
        Progress::Empty
    );
    assert_eq!(queue.status()?.spent_micros, 0);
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
async fn cancelled_after_dispatch_is_never_sent_again() -> Result {
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project) = example(tmp.path(), &server)?;
    cloud(&access, &project)?;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400).set_delay(Duration::from_secs(30)))
        .expect(1)
        .mount(&server)
        .await;
    {
        let attempt = access.round(&project, Round::Practice, None, || false);
        tokio::pin!(attempt);
        tokio::select! {
            _=&mut attempt=>return Err("early completion".into()),
            res=tokio::time::timeout(Duration::from_secs(10), async{
                while server.received_requests().await.is_none_or(|s|s.is_empty()){
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })=>res?,
        }
    }
    assert_eq!(
        access
            .round(&project, Round::Practice, None, || panic!("duplicate"))
            .await?,
        Progress::Empty
    );
    assert_eq!(
        access.pack_history(&project)?[0].practice,
        Some(Verdict::Interrupted)
    );
    assert_eq!(access.background(&project)?.status()?.spent_micros, 10000);
    assert!(access.proposals(&project)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn replay_cart_practice() -> Result {
    use crate::{
        background::model,
        pack::practice::{self, Trial},
    };
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project) = example(tmp.path(), &server)?;
    let before = snapshot(&project)?;
    let store = access.project_store(&project)?;
    let job = practice::schedule(&store, &project)?.ok_or("practice")?;
    let trial = Trial::load(&store, &project, &job)?;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/practice-cart.json");
    let replay = ievolve_model::Replay::new(ievolve_model::Recording::load(&path)?)?;
    let request = ModelRequest {
        model: crate::LOCAL_MODEL.into(),
        effort: "none".into(),
        tools: [].into(),
        items: vec![ievolve_model::encode(NewInput::User(
            trial.prompt().ok_or("prompt")?.into(),
        ))?],
        max_output_tokens: 1024,
    };
    assert!(Trial::begin(&store, &job, &trial.binding())?);
    let (message, usage) = model::complete(&replay, &request).await?;
    assert!(usage.input > 0 && usage.output > 0);
    let answer = model::output(&message)?;
    assert_eq!(replay.remaining()?, 0);
    // The recorded model selected the right test but invented two field names.
    assert!(answer.contains("failed_before"));
    assert!(trial.save(&store, &answer)?);
    drop(store);
    assert_eq!(
        access.pack_history(&project)?[0].practice,
        Some(Verdict::EvidenceMismatch)
    );
    assert!(access.proposals(&project)?.is_empty());
    assert_eq!(snapshot(&project)?, before);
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
async fn a_scripted_exact_citation_exposes_only_an_inactive_proposal() -> Result {
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project) = example(tmp.path(), &server)?;
    cloud(&access, &project)?;
    let before = snapshot(&project)?;
    let evidence =
        json!({"test":"restores_final_line_1_28efeccb6edc","before":"failed","after":"passed"});
    Mock::given(method("POST")).respond_with(answer_with_calls(json!([{
        "type":"message","role":"assistant","content":[{"type":"output_text","text":evidence.to_string()}]
    }]))).expect(1).mount(&server).await;
    assert_eq!(
        access
            .round(&project, Round::Practice, None, || false)
            .await?,
        Progress::Advanced
    );
    assert_eq!(
        access.pack_history(&project)?[0].practice,
        Some(Verdict::Passed)
    );
    assert_eq!(access.proposals(&project)?.len(), 1);
    assert!(access.project_store(&project)?.entries()?.is_empty());
    assert_eq!(snapshot(&project)?, before);
    assert_eq!(
        access
            .round(&project, Round::Practice, None, || panic!(
                "already finished"
            ))
            .await?,
        Progress::Empty
    );
    Ok(())
}
