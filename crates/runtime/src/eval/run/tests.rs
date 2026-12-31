use super::super::trial::cart::fixture_for;
use super::*;
use crate::access::tests::answer_with_calls;
use serde_json::json;
use wiremock::{Mock, MockServer, matchers::method};

type Test = Result<(), Box<dyn std::error::Error>>;
const PACK: &str = "cart-totals";

fn pair() -> RunRequest {
    RunRequest::New {
        arms: vec![Arm::B, Arm::D],
        selection: Selection {
            model: "gpt-6-luna".into(),
            effort: "none".into(),
        },
        budget: 500_000,
    }
}

#[test]
fn the_comparison_window_cannot_be_extended_or_moved_backwards() {
    assert_eq!(time_left(100, 100), Some(72 * 3600));
    assert_eq!(time_left(100, 100 + 72 * 3600 - 1), Some(1));
    assert_eq!(time_left(100, 100 + 72 * 3600), None);
    assert_eq!(time_left(100, 99), None);
    assert_eq!(time_left(i64::MIN, i64::MAX), None);
}

#[tokio::test]
#[ignore = "requires the local command runner and Python 3"]
async fn declining_or_losing_project_consent_cannot_reserve_or_dispatch() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, _) = fixture_for(dir.path(), &server, Split::Holdout)?;
    let project = dir.path().join("shop");
    let plan = owner.plan_evaluation(&project, PACK, pair())?;
    let p = plan.preview();
    assert_eq!((p.runs, p.per_run, p.upper_bound), (2, 250_000, 500_000));
    assert_eq!(p.effect_claim, "unproven");
    assert_eq!(
        (p.pairs.planned, p.pairs.observed, p.retry_attempts),
        (1, 0, 0)
    );
    assert!(owner.run_evaluation(plan, |_| false).await.is_err());
    let plan = owner.plan_evaluation(&project, PACK, pair())?;
    owner.set(&project, false)?;
    assert!(owner.run_evaluation(plan, |_| true).await.is_err());
    assert!(server.received_requests().await.ok_or("mock")?.is_empty());
    owner.set(&project, true)?;
    assert!(
        owner
            .plan_evaluation(&project, PACK, RunRequest::Latest)
            .is_err()
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires the local command runner and Python 3"]
async fn a_definitive_failure_is_not_repeated_or_exposed_to_the_next_arm() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, _) = fixture_for(dir.path(), &server, Split::Holdout)?;
    let project = dir.path().join("shop");
    let memory = owner.memory_command(&project, "/memory")?;
    let plan = owner.plan_evaluation(&project, PACK, pair())?;
    Mock::given(method("POST"))
        .respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done"}]}])))
        .mount(&server).await;
    let summary = owner.run_evaluation(plan, |p| p.runs == 2).await?;
    assert_eq!(summary.status, "complete", "{:?}", summary.receipts);
    assert_eq!((summary.pairs.planned, summary.pairs.missing), (1, 0));
    assert!(
        summary
            .receipts
            .iter()
            .all(|r| r.outcome == Outcome::Failed)
    );
    for private in [
        "SEALED_",
        "total_cents",
        "independent.py",
        "Keep cart",
        "UNRELATED_DRAFT",
    ] {
        assert!(!serde_json::to_string(&summary)?.contains(private));
    }
    let resumed = owner.plan_evaluation(&project, PACK, RunRequest::Resume(summary.id))?;
    assert_eq!(resumed.preview().runs, 0);
    let same = owner
        .run_evaluation(resumed, |_| panic!("nothing to run"))
        .await?;
    assert_eq!(summary.receipts, same.receipts);
    let requests = server.received_requests().await.ok_or("mock")?;
    assert_eq!(requests.len(), 2);
    for request in requests {
        let text = std::str::from_utf8(&request.body)?;
        assert!(text.contains("Keep cart totals"));
        assert!(!text.contains("SEALED_"));
        assert!(!text.contains("UNRELATED_DRAFT"));
    }
    assert_eq!(
        memory.lines,
        owner.memory_command(&project, "/memory")?.lines
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires the local command runner and Python 3"]
async fn recovery_skips_a_paid_slot_and_rejects_two_resumers() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, comparison) = fixture_for(dir.path(), &server, Split::Holdout)?;
    let project = dir.path().join("shop");
    let mut plan = owner.plan_evaluation(&project, PACK, pair())?;
    let first = plan.batch.schedule.pending()[0];
    plan.batch.schedule.start(first)?;
    let store = runs::catalog(&plan.root, &*owner.credentials)?;
    let saved = store.new_evaluation_run(
        PACK,
        1,
        &comparison.candidate().content_sha,
        &[first.task],
        &plan.batch.encode()?,
    )?;
    drop(store);
    drop(plan);
    owner.memory_command(
        &project,
        "/remember Extra | cart.py | total_cents | Never use this new hint.",
    )?;
    let resumed = owner.plan_evaluation(&project, PACK, RunRequest::Latest)?;
    let stale = owner.plan_evaluation(&project, PACK, RunRequest::Resume(saved.id))?;
    let preview = resumed.preview();
    assert_eq!(
        (
            preview.pairs.planned,
            preview.pairs.missing,
            preview.retry_attempts
        ),
        (1, 1, 0)
    );
    assert_eq!(
        (preview.resume, preview.runs, preview.remaining),
        (Some(saved.id), 1, 250_000)
    );
    Mock::given(method("POST"))
        .respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done"}]}])))
        .mount(&server).await;
    let result = owner.run_evaluation(resumed, |_| true).await?;
    assert_eq!(result.status, "insufficient_evidence");
    assert_eq!(
        result.receipts[0].outcome,
        Outcome::Missing(Missing::Interrupted)
    );
    assert_eq!(result.receipts[1].outcome, Outcome::Failed);
    assert!(owner.run_evaluation(stale, |_| true).await.is_err());
    let requests = server.received_requests().await.ok_or("mock")?;
    assert_eq!(requests.len(), 1);
    let text = std::str::from_utf8(&requests[0].body)?;
    assert!(text.contains("Keep cart totals"));
    assert!(!text.contains("Never use this new hint."));
    Ok(())
}

#[tokio::test]
#[ignore = "requires the local command runner and Python 3"]
async fn a_capped_retry_cannot_block_an_already_reserved_arm() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, comparison) = fixture_for(dir.path(), &server, Split::Holdout)?;
    let project = dir.path().join("shop");
    let mut request = pair();
    if let RunRequest::New { budget, .. } = &mut request {
        *budget = 1_000_000;
    }
    let mut plan = owner.plan_evaluation(&project, PACK, request)?;
    let first = plan.batch.schedule.pending()[0];
    let lease = runs::lease(&plan.root)?;
    assert!(owner.remove_evaluation(&project, first.task).is_err());
    drop(lease);
    let store = runs::catalog(&plan.root, &*owner.credentials)?;
    let create = |body: &[u8]| {
        store.new_evaluation_run(
            PACK,
            1,
            &comparison.candidate().content_sha,
            &[first.task],
            body,
        )
    };
    for _ in 0..2 {
        create(&plan.batch.encode()?)?;
    }
    plan.batch.schedule.start(first)?;
    let mut missing = plan.batch.schedule.receipts().remove(0);
    missing.outcome = Outcome::Missing(Missing::Provider);
    plan.batch.schedule.finish(missing)?;
    create(&plan.batch.encode()?)?;
    drop(store);
    let expired = Trial::scheduled(&owner, &comparison, Arm::A, 250_000, 30, 1)
        .execute()
        .await;
    assert_eq!(expired.outcome, Outcome::Missing(Missing::Limit));
    assert!(server.received_requests().await.ok_or("mock")?.is_empty());
    assert!(owner.plan_evaluation(&project, PACK, pair()).is_err());
    let resumed = owner.plan_evaluation(&project, PACK, RunRequest::Latest)?;
    assert_eq!(resumed.preview().runs, 1);
    Mock::given(method("POST"))
        .respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done"}]}])))
        .mount(&server).await;
    let result = owner.run_evaluation(resumed, |_| true).await?;
    assert_eq!(result.status, "insufficient_evidence");
    assert_eq!(
        result.receipts[0].outcome,
        Outcome::Missing(Missing::Provider)
    );
    assert_eq!(result.receipts[1].outcome, Outcome::Failed);
    assert_eq!(server.received_requests().await.ok_or("mock")?.len(), 1);
    Ok(())
}
