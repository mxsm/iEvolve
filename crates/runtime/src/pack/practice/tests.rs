use super::{fixture::fixture, *};
use crate::{CloudAccess, access::tests::answer_with_calls, background::Round};
use ievolve_evolve::{Control, Progress};
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, matchers::method};

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

async fn practice(owner: &CloudAccess, project: &Path, record: Option<&Path>) -> Test<Progress> {
    Ok(owner
        .round(project, Round::Practice, record, || false)
        .await?)
}

fn call(id: &str, name: &str, args: Value) -> Value {
    json!({"type":"function_call","call_id":id,"name":name,"arguments":args.to_string()})
}

fn done() -> Value {
    json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done"}]}])
}

async fn reply(server: &MockServer, items: Value) {
    Mock::given(method("POST"))
        .respond_with(answer_with_calls(items))
        .up_to_n_times(1)
        .mount(server)
        .await;
}

#[tokio::test]
#[ignore = "requires the local command runner and Python 3"]
async fn only_holdouts_never_create_an_attempt_or_a_charge() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, project) = fixture(dir.path(), &server, false)?;
    assert_eq!(practice(&owner, &project, None).await?, Progress::Empty);
    let status = owner.background(&project)?.status()?;
    assert_eq!(status.spent_micros, 0);
    assert!(status.pending.is_empty());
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
#[ignore = "requires the local command runner and Python 3"]
async fn an_unapproved_candidate_practices_in_arm_d_without_touching_the_project() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, project) = fixture(dir.path(), &server, true)?;
    let queue = owner.background(&project)?;
    queue.control(Control::RevokeCloud)?;
    assert_eq!(
        practice(&owner, &project, None).await?,
        Progress::NoProvider
    );
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    assert_eq!(queue.status()?.spent_micros, 0);
    queue.control(Control::AllowCloud)?;
    let (id, offer) = {
        let store = owner.project_store(&project)?;
        let candidates = offers::checked(&store)?;
        let [item] = candidates.as_slice() else {
            return Err("one draft".into());
        };
        (crate::pack::proposal::pack_id(&item.proposal.key), item.id)
    };
    let edit = json!({"path":"messages/order.py","old_string":"item[\"cents\"]","new_string":"item[\"cents\"] * item[\"quantity\"]"});
    let evidence = json!({"pack":id,"key":"prior_example","source":"file","reference":"sample.json","quote":r#"{"cents": 7, "quantity": 1}"#,"reason":""});
    reply(
        &server,
        json!([
            call("read", "read", json!({"path":"sample.json"})),
            call("source", "read", json!({"path":"messages/order.py"})),
            call("before", "edit", edit.clone())
        ]),
    )
    .await;
    reply(
        &server,
        json!([
            call("cite", "record_evidence", evidence),
            call("after", "edit", edit)
        ]),
    )
    .await;
    reply(&server, done()).await;
    let before = owner.memory_command(&project, "/memory")?.lines;
    let original = std::fs::read(project.join("messages/order.py")).ok();
    assert_eq!(practice(&owner, &project, None).await?, Progress::Advanced);
    assert_eq!(
        std::fs::read(project.join("messages/order.py")).ok(),
        original
    );
    assert_eq!(before, owner.memory_command(&project, "/memory")?.lines);
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 3);
    for req in &requests {
        let text = std::str::from_utf8(&req.body)?;
        assert!(!text.contains("SEALED_"));
        assert!(!text.contains("independent.py"));
        assert!(text.contains("record_evidence"));
    }
    assert!(std::str::from_utf8(&requests[1].body)?.contains("prior_example"));
    let retry = std::str::from_utf8(&requests[2].body)?;
    assert!(retry.contains("Quote confirmed."));
    assert!(!retry.contains("File changed or has not been read."));
    let spent = queue.status()?.spent_micros;
    assert!(spent > 0 && spent <= 10_000);
    {
        let store = owner.project_store(&project)?;
        assert_eq!(store.practice_attempts(offer)?, [Verdict::Passed]);
        let saved = store.pack_versions()?;
        assert_eq!(saved[0].state, "practiced");
        assert_eq!(saved[0].effect_claim, "unproven");
        assert!(store.latest_evaluation_run(&id, 1)?.is_none());
    }
    assert_eq!(practice(&owner, &project, None).await?, Progress::Empty);
    Ok(())
}

#[tokio::test]
#[ignore = "requires the local command runner and Python 3"]
async fn three_failed_edits_exhaust_the_offer_without_a_fourth_dispatch() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, project) = fixture(dir.path(), &server, true)?;
    for _ in 0..3 {
        reply(&server, done()).await;
        assert_eq!(practice(&owner, &project, None).await?, Progress::Advanced);
    }
    assert_eq!(practice(&owner, &project, None).await?, Progress::Empty);
    assert_eq!(server.received_requests().await.ok_or("requests")?.len(), 3);
    let history = owner.pack_history(&project)?;
    assert_eq!(history[0].attempts, [Verdict::EvidenceMismatch; 3]);
    assert!(owner.proposals(&project)?.is_empty());
    Ok(())
}

#[tokio::test]
#[ignore = "requires the local command runner and Python 3"]
async fn a_legacy_grant_can_still_practice_a_literal_behind_a_directory_rule() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, project) = fixture(dir.path(), &server, true)?;
    let db = owner.consent.state_root(&project, false)?.join("state.db");
    rusqlite::Connection::open(db)?.execute("UPDATE queue_settings SET practice_cloud=0", [])?;
    assert_eq!(
        practice(&owner, &project, None).await?,
        Progress::NoProvider
    );
    let pending = owner.background(&project)?.status()?.pending;
    assert_eq!(pending.len(), 1);
    std::fs::create_dir_all(project.join("messages"))?;
    std::fs::write(project.join("messages/return.py"), "version = 1\n")?;
    offers::tests::record_with_quote(
        &owner.project_store(&project)?,
        false,
        "messages/return.py missed a regression.",
    )?;
    reply(&server, done()).await;
    assert_eq!(practice(&owner, &project, None).await?, Progress::Advanced);
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 1);
    let request = std::str::from_utf8(&requests[0].body)?;
    assert!(request.contains("Practice only."));
    assert!(!request.contains("sample.json"));
    assert!(!request.contains("SEALED_"));
    let store = owner.project_store(&project)?;
    assert!(!store.queue_settings()?.practice_cloud);
    let offers = offers::checked(&store)?;
    assert_eq!(offers.len(), 2);
    for offer in offers {
        let literal = offer.proposal.related_pattern().is_none();
        assert_eq!(
            store.practice_attempts(offer.id)?.len(),
            usize::from(literal)
        );
    }
    Ok(())
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "One bounded model attempt on the disposable reader example"]
async fn record_catalog_practice() -> Test {
    let output = std::env::var_os("IEVOLVE_TEST_CATALOG_RECORD").ok_or("recording path")?;
    let path = Path::new(&output);
    assert!(!path.try_exists()?);
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, project) = fixture(dir.path(), &server, true)?;
    let owner = crate::access::tests::example_provider(owner)?;
    let progress = practice(&owner, &project, Some(path)).await?;
    let status = owner.background(&project)?.status()?;
    eprintln!(
        "Observed trial {progress:?}, {} charged, {:?}",
        status.spent_micros,
        owner.pack_history(&project)?[0].attempts
    );
    assert!(status.spent_micros <= 10_000);
    assert_eq!(progress, Progress::Advanced);
    assert!(!ievolve_model::Recording::load(path)?.turns.is_empty());
    Ok(())
}

#[tokio::test]
#[ignore = "requires the local command runner and Python 3"]
async fn replay_catalog_practice() -> Test {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/catalog-practice.json");
    let recording = ievolve_model::Recording::load(&path)?;
    assert!(!recording.turns.is_empty());
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, project) = fixture(dir.path(), &server, true)?;
    let owner = owner.for_recording(&recording);
    crate::access::tests::replay_responses(&server, &recording).await;
    assert_eq!(practice(&owner, &project, None).await?, Progress::Advanced);
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), recording.turns.len());
    for (turn, request) in recording.turns.iter().zip(sent) {
        assert!(
            request.body == ievolve_model::openai::response_body(&turn.request)?,
            "practice request changed"
        );
        let text = std::str::from_utf8(&request.body)?;
        assert!(!text.contains("SEALED_"));
        assert!(!text.contains("independent.py"));
    }
    let history = owner.pack_history(&project)?;
    assert_eq!(history[0].attempts, [Verdict::Passed]);
    assert_eq!(owner.pack_versions(&project)?[0].effect_claim, "unproven");
    Ok(())
}

#[tokio::test]
#[ignore = "requires the local command runner and Python 3"]
async fn removing_the_last_match_before_dispatch_costs_no_attempt() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, project) = fixture(dir.path(), &server, true)?;
    let queue = owner.background(&project)?;
    queue.control(Control::RevokeCloud)?;
    assert_eq!(
        practice(&owner, &project, None).await?,
        Progress::NoProvider
    );
    assert_eq!(queue.status()?.pending.len(), 1);
    let task = owner.project_store(&project)?.practice_tasks()?[0].id;
    owner.remove_evaluation(&project, task)?;
    queue.control(Control::AllowCloud)?;
    assert_eq!(practice(&owner, &project, None).await?, Progress::Empty);
    assert!(owner.pack_history(&project)?[0].attempts.is_empty());
    assert!(queue.status()?.pending.is_empty());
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
