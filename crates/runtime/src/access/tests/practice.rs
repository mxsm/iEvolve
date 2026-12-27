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

// Keep the historical strsim exercise tied to its original request.
pub(super) fn recorded(run: &ievolve_model::Recording) -> Result<ModelRequest> {
    let [turn] = run.turns.as_slice() else {
        return Err("one turn".into());
    };
    Ok(turn.request.clone())
}

fn reply(text: &str) -> ResponseTemplate {
    answer_with_calls(json!([{
        "type":"message","role":"assistant","content":[{"type":"output_text","text":text}]
    }]))
}

const RIGHT: &str =
    r#"[null,{"test":"restores_final_line_1_28efeccb6edc","before":"failed","after":"passed"}]"#;

#[tokio::test]
async fn wrong_answers_revise_the_wording_a_limited_number_of_times() -> Result {
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project) = example(tmp.path(), &server)?;
    cloud(&access, &project)?;
    let before = snapshot(&project)?;
    Mock::given(method("POST"))
        .respond_with(reply(
            r#"[{"test":"file_is_present","before":"passed","after":"passed"},null]"#,
        ))
        .expect(3)
        .mount(&server)
        .await;
    for n in 1..=3 {
        let round = access.round(&project, Round::Practice, None, || false);
        assert_eq!(round.await?, Progress::Advanced);
        let report = access.pack_history(&project)?;
        assert_eq!(report[0].practice, Some(Verdict::EvidenceMismatch));
        assert_eq!(report[0].attempts, vec![Verdict::EvidenceMismatch; n]);
        assert!(access.proposals(&project)?.is_empty());
    }
    assert_eq!(access.background(&project)?.status()?.spent_micros, 420);
    assert!(access.reject_proposal(&project, 1, "invalid").is_err());
    assert_eq!(
        access
            .round(&project, Round::Practice, None, || panic!("retired"))
            .await?,
        Progress::Empty
    );
    assert_eq!(snapshot(&project)?, before);
    let sent = server.received_requests().await.ok_or("requests")?;
    let bodies = sent
        .iter()
        .map(|r| String::from_utf8_lossy(&r.body))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(bodies.len(), 3);
    let sent = bodies.into_iter().collect::<String>();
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
    // A new review starts with the first wording again, but keeps the pack's
    // version history after the old offer has exhausted its three attempts.
    stage(&access, &project, "cart.js still lacks coverage.", true)?;
    assert!(access.pack_history(&project)?[0].attempts.is_empty());
    let store = access.project_store(&project)?;
    let versions = store.pack_versions()?;
    assert_eq!(versions.len(), 4);
    let latest = &versions[0];
    assert_eq!((latest.version, latest.parent_version), (4, Some(3)));
    assert_ne!(latest.review_id, versions[1].review_id);
    let offer = crate::pack::offers::checked(&store)?.pop().ok_or("offer")?;
    assert!(offer.proposal.source.policy.contains("version = 4\n"));
    assert!(
        offer
            .proposal
            .source
            .policy
            .contains("For cart.js, cite the regression test")
    );
    assert_eq!(
        store.pack_content(&latest.id, 4)?,
        serde_json::to_vec(&offer.proposal.source)?
    );
    Ok(())
}

#[tokio::test]
async fn the_wording_that_passed_is_the_one_proposed() -> Result {
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project) = example(tmp.path(), &server)?;
    cloud(&access, &project)?;
    for text in ["[null,null]", RIGHT] {
        Mock::given(method("POST"))
            .respond_with(reply(text))
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;
        let round = access.round(&project, Round::Practice, None, || false);
        assert_eq!(round.await?, Progress::Advanced);
    }
    // Every call opens the project store again.
    assert_eq!(
        access.pack_history(&project)?[0].attempts,
        [Verdict::EvidenceMismatch, Verdict::Passed]
    );
    let offers = access.proposals(&project)?;
    let [offer] = offers.as_slice() else {
        return Err("one proposal".into());
    };
    let policy = &offer.proposal.source.policy;
    assert!(policy.contains("version = 2\n"));
    let sent = server.received_requests().await.ok_or("requests")?;
    let last = String::from_utf8_lossy(&sent.last().ok_or("last")?.body).into_owned();
    let rule = "Before finishing a change to cart.js, name one test";
    assert!(policy.contains(rule) && last.contains(rule));
    let versions = access.project_store(&project)?.pack_versions()?;
    let [second, first] = versions.as_slice() else {
        return Err("expected two versions".into());
    };
    assert_eq!(second.parent_version, Some(first.version));
    assert_ne!(first.content_sha, second.content_sha);
    assert_eq!(second.state, "practiced");
    assert_ne!(first.state, "practiced");
    assert_eq!(
        access
            .project_store(&project)?
            .pack_content(&second.id, 2)?,
        serde_json::to_vec(&offer.proposal.source)?
    );
    // Another project has neither the proposal nor its attempts.
    let other = tmp.path().join("elsewhere");
    fs::create_dir(&other)?;
    assert!(access.pack_history(&other)?.is_empty());
    assert!(access.project_store(&other)?.pack_versions()?.is_empty());
    let blob = access
        .consent
        .state_root(&project, false)?
        .join("blobs")
        .join(&second.content_sha);
    fs::remove_file(&blob)?;
    assert!(access.proposals(&project).is_err());
    assert!(!blob.try_exists()?);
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

#[cfg(feature = "live")]
pub(crate) fn example_provider(mut access: CloudAccess) -> Result<CloudAccess> {
    // Only the provider reads an existing credential. Project keys stay in memory.
    struct ExampleKeys(Arc<dyn Credentials>);
    impl Credentials for ExampleKeys {
        fn save(
            &self,
            name: &str,
            secret: &SecretString,
        ) -> std::result::Result<(), CredentialError> {
            assert_ne!(name, NAME);
            self.0.save(name, secret)
        }

        fn get(&self, name: &str) -> std::result::Result<SecretString, CredentialError> {
            if name == NAME {
                SystemCredentials.get(name)
            } else {
                self.0.get(name)
            }
        }
    }

    access.endpoint = CloudAccess::system()?.endpoint;
    access.credentials = Arc::new(ExampleKeys(access.credentials));
    Ok(access)
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "One paid practice request for a disposable cart example"]
async fn record_cloud_cart_practice() -> Result {
    let path = PathBuf::from(
        std::env::var_os("IEVOLVE_TEST_CLOUD_PRACTICE_RECORD").ok_or("recording path")?,
    );
    assert!(!path.try_exists()?);
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project) = example(tmp.path(), &server)?;
    let before = snapshot(&project)?;
    let access = example_provider(access)?;
    access.set(&project, true)?;
    let queue = access.background(&project)?;
    queue.control(Control::AllowCloud)?;
    let progress = access
        .round(&project, Round::Practice, Some(&path), || false)
        .await?;
    let spent = queue.status()?.spent_micros;
    let attempts = &access.pack_history(&project)?[0].attempts;
    eprintln!("Practice {progress:?}, attempts {attempts:?}, charged {spent} microdollars");
    assert_eq!(progress, Progress::Advanced);
    assert_eq!(attempts.len(), 1);
    assert_eq!(snapshot(&project)?, before);
    assert!(path.is_file());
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
    let run = ievolve_model::Recording::load(&path)?;
    let prompt = trial.prompt().ok_or("missing exercise")?;
    for forbidden in [
        "private evaluation canary",
        "holdout",
        "function ",
        "module.exports",
        "other/cart.js",
    ] {
        assert!(!prompt.contains(forbidden));
    }
    let request = ModelRequest {
        model: ievolve_evolve::CLOUD_MODEL.into(),
        effort: "none".into(),
        tools: [].into(),
        items: vec![ievolve_model::encode(NewInput::User(prompt.into()))?],
        max_output_tokens: 4096,
    };
    assert_eq!(run.model, request.model);
    assert_eq!(run.turns.len(), 1);
    let replay = ievolve_model::Replay::new(run)?;
    assert!(Trial::begin(&store, &job, &trial.binding())?);
    let (message, usage) = model::complete(&replay, &request).await?;
    assert!(usage.input > 0 && usage.output > 0);
    let answer = model::output(&message)?;
    assert_eq!(replay.remaining()?, 0);
    assert_eq!(answer, RIGHT);
    assert!(trial.save(&store, &answer)?);
    drop(store);
    assert_eq!(
        access.pack_history(&project)?[0].attempts,
        [Verdict::Passed]
    );
    assert_eq!(access.proposals(&project)?.len(), 1);
    assert!(access.project_store(&project)?.entries()?.is_empty());
    let other = tmp.path().join("other");
    fs::create_dir(&other)?;
    assert!(access.pack_history(&other)?.is_empty());
    assert!(access.proposals(&other)?.is_empty());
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
    super::eval_holdout::reserve(&access, &project)?;
    cloud(&access, &project)?;
    let before = snapshot(&project)?;
    Mock::given(method("POST"))
        .respond_with(reply(RIGHT))
        .expect(1)
        .mount(&server)
        .await;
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
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 1);
    super::eval_holdout::assert_separate(&requests[0].body, "restores_final_line")?;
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
