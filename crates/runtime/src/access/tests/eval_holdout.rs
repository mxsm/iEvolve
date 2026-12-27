//! Inspect the actual requests made by unrelated work in a holdout project.
use super::*;
use crate::{
    background::Round,
    eval::{Class, Split},
    evidence::Kind,
};
use ievolve_evolve::{Control, Progress};
use serde_json::json;

const GOAL: &str = "EVAL_GOAL_61DD9";
const HIDDEN: &str = "EVAL_HIDDEN_33BAC";
const REFERENCE: &str = "EVAL_REFERENCE_4AC58";
const SOURCE: &str = "EVAL_SOURCE_D870E";
const CHECK: &str = "EVAL_CHECK_C31A0";
const ORDINARY: &str = "Preserve invoice ordering for BILLING_0F2C1.";

pub(super) struct Reserved {
    session: String,
    entry: i64,
    correction: i64,
    quote: String,
}

pub(super) fn reserve(access: &CloudAccess, project: &Path) -> Result<Reserved> {
    let store = access.project_store(project)?;
    store.set_collection(true)?;
    let session = store.create_session()?;
    let quote = format!("reserved.py needs a regression test for {SOURCE}.");
    let correction = store
        .collect(&session, 1, Kind::Correction, &quote, &"".into())?
        .ok_or("missing correction")?;
    let check = json!({"verdict":"failed","output":format!("{CHECK} {}", "x".repeat(4100))});
    store
        .collect(&session, 2, Kind::Check, &check.to_string(), &"".into())?
        .ok_or("missing failed check")?;
    let bytes = serde_json::to_vec(&json!({
        "origin": {"Task": {"session":session,"message":1}},
        "description": {"goal":GOAL,"command":"python3 test.py"},
        "initial": {"reserved.py":"result = 0"},
        "reference": {"reserved.py":format!("result = 1 # {REFERENCE}")},
        "hidden": {"test.py":format!("from reserved import result\nassert result == 1, '{HIDDEN}'")}
    }))?;
    let entry = store.save_task_evaluation(
        Split::Holdout,
        Class::Regression,
        &"a".repeat(64),
        &"b".repeat(64),
        &bytes,
        &session,
    )?;
    assert_eq!(store.evaluation(entry.id)?.1, bytes);
    Ok(Reserved {
        session,
        entry: entry.id,
        correction,
        quote,
    })
}

pub(super) fn assert_separate(body: &[u8], expected: &str) -> Result {
    let text = std::str::from_utf8(body)?;
    assert!(text.contains(expected), "missing expected input");
    for marker in [GOAL, HIDDEN, REFERENCE, SOURCE, CHECK] {
        assert!(!text.contains(marker), "sent reserved marker {marker}");
    }
    Ok(())
}

fn fixture(root: &Path, server: &MockServer) -> Result<(CloudAccess, PathBuf, Arc<FakeStore>)> {
    let project = root.join("project");
    fs::create_dir(&project)?;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(root, server, vault.clone());
    access.set(&project, true)?;
    Ok((access, project, vault))
}

pub(super) async fn reply(server: &MockServer, text: &str) {
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(answer_with_calls(json!([{
            "type":"message","role":"assistant","content":[{"type":"output_text","text":text}]
        }])))
        .up_to_n_times(1)
        .expect(1)
        .mount(server)
        .await;
}

#[tokio::test]
async fn fresh_task_works_while_reserved_session_stays_closed_after_removal() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project, vault) = fixture(temp.path(), &server)?;
    let reserved = reserve(&access, &project)?;
    reply(&server, "Done.").await;
    access
        .run_session(
            &project,
            None,
            ORDINARY,
            crate::DEFAULT_LIMITS,
            None,
            |_| Ok(()),
        )
        .await?;
    access.remove_evaluation(&project, reserved.entry)?;
    drop(access);
    let reopened = temporary(temp.path(), &server, vault);
    assert!(
        reopened
            .run_session(
                &project,
                Some(&reserved.session),
                "continue",
                crate::DEFAULT_LIMITS,
                None,
                |_| Ok(()),
            )
            .await
            .is_err_and(|e| e.code == "evaluation_session_reserved")
    );
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), 1);
    assert_separate(&sent[0].body, ORDINARY)
}

#[tokio::test]
async fn only_unreserved_sources_reach_reviews_and_memory_or_support_quotes() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project, _) = fixture(temp.path(), &server)?;
    let reserved = reserve(&access, &project)?;
    {
        let store = access.project_store(&project)?;
        store
            .collect(
                &store.create_session()?,
                1,
                Kind::Correction,
                ORDINARY,
                &"".into(),
            )?
            .ok_or("missing ordinary correction")?;
        store.queue_control(Control::Enable)?;
    }
    access.background(&project)?.control(Control::AllowCloud)?;
    // Even a fabricated reply with an exact reserved citation must fail support.
    let quotes = json!([{"id":reserved.correction,"quote":reserved.quote}]);
    let review = json!({"cause":"A missing boundary test.","quotes":quotes});
    let memory = json!([{
        "action":"add","draft":{"topic":"Billing","text":"Check each order.","scope":"project","cues":["order"]},
        "quotes":quotes
    }]);
    for (round, answer) in [
        (Round::Retrospect, review),
        (Round::Consolidate(true), memory),
    ] {
        reply(&server, &answer.to_string()).await;
        assert_eq!(
            access.round(&project, round, None, || false).await?,
            Progress::Advanced
        );
    }
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 2);
    for request in requests {
        assert_separate(&request.body, ORDINARY)?;
    }
    let store = access.project_store(&project)?;
    assert!(
        matches!(store.reviews()?.as_slice(), [review] if review.guess && review.quotes.is_empty())
    );
    assert!(store.pack_proposals()?.is_empty());
    assert!(store.candidates()?.is_empty());
    assert!(store.schedule_review()?.is_none());
    assert!(store.schedule_consolidation(true)?.is_none());
    Ok(())
}

#[tokio::test]
async fn a_missing_reserved_check_is_never_opened_by_review_indexing() -> Result {
    let temp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, project, _) = fixture(temp.path(), &server)?;
    let reserved = reserve(&access, &project)?;
    access.remove_evaluation(&project, reserved.entry)?;
    // Only the oversized failed check uses a sealed evidence file here.
    let root = access.consent.state_root(&project, false)?;
    let mut files = fs::read_dir(root.join("evidence"))?;
    let check = files.next().ok_or("missing check file")??;
    assert!(files.next().is_none());
    fs::remove_file(check.path())?;
    let store = access.project_store(&project)?;
    store.queue_control(Control::Enable)?;
    assert!(store.schedule_review()?.is_none());
    assert!(store.schedule_consolidation(true)?.is_none());
    assert!(store.pack_proposals()?.is_empty());
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    Ok(())
}
