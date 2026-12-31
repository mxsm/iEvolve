use super::*;
use crate::access::tests::{FakeStore, assert_scrubbed, marked_output, temporary};
use ievolve_store::packs::Draft;
use std::{fs, sync::Arc};
use wiremock::MockServer;

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;
const PACK: &str = "cart-review";
const HIDDEN: &str = "SEALED_EVAL_PRIVATE_52";
const MEMORY: &str = "PRIVATE_CART_MEMORY_9F";

fn pack(store: &Store, version: u32) -> Test<Version> {
    Ok(store.save_pack(Draft {
        id: PACK,
        title: "Check the cart",
        version,
        bytes: format!("private-pack-{version} {}", marked_output()).as_bytes(),
        offer_id: None,
    })?)
}

fn fixture(owner: &CloudAccess, project: &Path) -> Test<(Version, Batch)> {
    fs::create_dir(project)?;
    owner.memory_command(
        project,
        &format!("/remember Cart | cart.py | total_cents | {MEMORY}"),
    )?;
    let store = owner.project_store(project)?;
    let candidate = pack(&store, 1)?;
    drop(store);
    let batch = completed_batch(owner, project, &candidate)?;
    assert!(batch.memories.values().all(|m| {
        m.context()
            .is_ok_and(|items| items.join("").contains(MEMORY))
    }));
    Ok((candidate, batch))
}

fn completed_batch(owner: &CloudAccess, project: &Path, candidate: &Version) -> Test<Batch> {
    let store = owner.project_store(project)?;
    let start = store.evaluations()?.len() * 2;
    let mut tasks = vec![];
    for (index, class) in [
        Class::Positive,
        Class::Negative,
        Class::Positive,
        Class::Negative,
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("{:064x}", start + index * 2);
        let change = format!("{:064x}", start + index * 2 + 1);
        let entry =
            store.save_evaluation(Split::Holdout, class, &source, &change, HIDDEN.as_bytes())?;
        tasks.push((entry.id, class));
    }
    drop(store);
    let local = crate::select(crate::LOCAL_MODEL, None)?;
    let frozen = memory::capture(owner, project, &local, "cart.py total_cents")?;
    let mut schedule = Schedule::new(&tasks, &[Arm::A, Arm::B, Arm::C, Arm::D], 1_000_000)?;
    for slot in schedule.pending() {
        schedule.start(slot)?;
        let mut receipt = schedule
            .receipts()
            .into_iter()
            .find(|r| r.task == slot.task && r.arm == slot.arm)
            .ok_or("missing receipt")?;
        receipt.outcome = Outcome::Passed;
        receipt.charge_uncertain = false;
        if slot.arm == Arm::D && slot.class == Class::Positive {
            receipt.triggered = true;
            receipt.checks_run = 1;
        }
        schedule.finish(receipt)?;
    }
    let batch = Batch {
        pack: candidate.id.clone(),
        version: candidate.version,
        content_sha: candidate.content_sha.clone(),
        model: local.model,
        effort: local.effort,
        executor: "native".into(),
        schedule,
        memories: tasks
            .into_iter()
            .map(|(id, _)| (id, frozen.clone()))
            .collect(),
        tools_hash: tools_hash(owner, project)?,
    };
    Ok(batch)
}

pub(crate) fn approval_fixture(
    owner: &CloudAccess,
    project: &Path,
    version: &Version,
    complete: bool,
) -> Test<Saved> {
    let mut batch = completed_batch(owner, project, version)?;
    if !complete {
        batch.schedule = Schedule::new(batch.schedule.tasks(), &[Arm::B, Arm::D], 1_000_000)?;
    }
    save(owner, project, &batch)
}

fn save(owner: &CloudAccess, project: &Path, batch: &Batch) -> Test<Saved> {
    let store = owner.project_store(project)?;
    Ok(store.new_evaluation_run(
        &batch.pack,
        batch.version,
        &batch.content_sha,
        &batch.memories.keys().copied().collect::<Vec<_>>(),
        &batch.encode()?,
    )?)
}

#[tokio::test]
async fn the_same_saved_run_has_a_stable_private_report_and_no_project_effects() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let open = || temporary(dir.path(), &server, vault.clone());
    let owner = open();
    let project = dir.path().join("shop");
    let other = dir.path().join("elsewhere");
    let (version, batch) = fixture(&owner, &project)?;
    let saved = save(&owner, &project, &batch)?;
    let (_, mut another) = fixture(&owner, &other)?;
    another.schedule = Schedule::new(another.schedule.tasks(), &[Arm::B, Arm::D], 1_000_000)?;
    assert_eq!(save(&owner, &other, &another)?.id, saved.id);
    let report = owner.evaluation_report(&project, PACK, None)?;
    assert_eq!(report.id, saved.id);
    assert_eq!(report.decision.behavior, Behavior::Verified);
    assert_eq!(report.decision.benefit, Benefit::Unproven);
    assert_eq!(
        report.date,
        time::OffsetDateTime::from_unix_timestamp(saved.created_at)?
            .date()
            .to_string()
    );
    assert_eq!(report.receipts.len(), 16);
    assert_eq!(
        (
            report.pairs.planned,
            report.pairs.observed,
            report.pairs.non_ties
        ),
        (4, 4, 0)
    );
    assert_eq!(report.pairs.best_p_value, 0.0625);
    assert!(!report.pairs.attainable);
    let json = serde_json::to_string(&report)?;
    assert_scrubbed(&json);
    for private in [
        HIDDEN,
        MEMORY,
        "private-pack-",
        "cart.py",
        "memories",
        "tools_hash",
        "total_cents",
    ] {
        assert!(!json.contains(private));
    }
    drop(owner);
    let owner = open();
    let repeat = owner.evaluation_report(&project, PACK, Some(saved.id))?;
    assert_eq!(json, serde_json::to_string(&repeat)?);
    assert_eq!(
        owner
            .evaluation_report(&other, PACK, Some(saved.id))?
            .decision
            .behavior,
        Behavior::InsufficientEvidence
    );
    assert!(
        owner
            .evaluation_report(&project, "other", Some(saved.id))
            .is_err()
    );
    let store = owner.project_store(&project)?;
    assert_eq!(store.pack_versions()?, vec![version]);
    assert_eq!(store.evaluation_run(saved.id)?.revision, saved.revision);
    pack(&store, 2)?;
    drop(store);
    assert!(owner.evaluation_report(&project, PACK, None).is_err());
    assert_eq!(
        owner
            .evaluation_report(&project, PACK, Some(saved.id))?
            .version,
        1
    );
    assert!(server.received_requests().await.ok_or("mock")?.is_empty());
    Ok(())
}

#[tokio::test]
async fn only_a_category_can_reach_revision_and_withdrawal_does_not_restore_a_win() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let owner = temporary(dir.path(), &server, Arc::new(FakeStore::default()));
    let project = dir.path().join("shop");
    let (_, mut batch) = fixture(&owner, &project)?;
    let old = save(&owner, &project, &batch)?;
    let store = owner.project_store(&project)?;
    let task = store.save_evaluation(
        Split::Holdout,
        Class::Regression,
        &"e".repeat(64),
        &"f".repeat(64),
        HIDDEN.as_bytes(),
    )?;
    drop(store);
    batch.memories.insert(
        task.id,
        batch.memories.values().next().ok_or("no memory")?.clone(),
    );
    let mut tasks = batch.schedule.tasks().to_vec();
    tasks.push((task.id, task.class));
    batch.schedule = Schedule::new(&tasks, &[Arm::B, Arm::D], 1_000_000)?;
    for slot in batch.schedule.pending() {
        batch.schedule.start(slot)?;
        let mut receipt = batch
            .schedule
            .receipts()
            .into_iter()
            .find(|r| r.task == slot.task && r.arm == slot.arm)
            .ok_or("missing receipt")?;
        receipt.outcome = if slot.task == task.id && slot.arm == Arm::D {
            Outcome::Failed
        } else {
            Outcome::Passed
        };
        receipt.charge_uncertain = false;
        if slot.arm == Arm::D && slot.class == Class::Positive {
            receipt.triggered = true;
            receipt.checks_run = 1;
        }
        batch.schedule.finish(receipt)?;
    }
    let last = save(&owner, &project, &batch)?;
    let report = owner.evaluation_report(&project, PACK, None)?;
    assert_eq!(report.id, last.id);
    assert_eq!(report.decision.behavior, Behavior::Failed);
    let hint: Option<Category> = owner.evaluation_revision_hint(&project, PACK)?;
    assert_eq!(serde_json::to_string(&hint)?, r#""regression""#);
    owner.remove_evaluation(&project, task.id)?;
    assert!(owner.evaluation_report(&project, PACK, None).is_err());
    assert!(
        owner
            .evaluation_report(&project, PACK, Some(last.id))
            .is_err()
    );
    assert!(owner.evaluation_revision_hint(&project, PACK).is_err());
    assert_eq!(
        owner
            .evaluation_report(&project, PACK, Some(old.id))?
            .decision
            .behavior,
        Behavior::Verified
    );
    assert!(server.received_requests().await.ok_or("mock")?.is_empty());
    Ok(())
}

#[tokio::test]
async fn preview_freezes_the_design_and_never_exposes_the_holdout() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let owner = temporary(dir.path(), &server, Arc::new(FakeStore::default()));
    let project = dir.path().join("shop");
    let (version, mut batch) = fixture(&owner, &project)?;
    let tasks = batch.schedule.tasks().to_vec();
    batch.schedule = Schedule::new(&tasks, &[Arm::B, Arm::D], 1_000_000)?;
    let slots = batch.schedule.pending();
    let preview = batch.preview(&version, None, &slots);
    assert_eq!((preview.runs, preview.retry_attempts), (8, 0));
    assert_eq!(preview.pairs.planned, 4);
    assert_eq!(preview.pairs.best_p_value, 0.0625);
    assert!(!preview.pairs.attainable);
    let json = serde_json::to_string(&preview)?;
    for private in [
        HIDDEN,
        MEMORY,
        "total_cents",
        "tasks",
        "memories",
        "cart.py",
        "receipts",
        "tools_hash",
    ] {
        assert!(
            !json.contains(private),
            "unexpected preview field {private}"
        );
    }
    let slot = slots[0];
    batch.schedule.start(slot)?;
    let mut receipt = batch.schedule.receipts().remove(0);
    receipt.charge_uncertain = false;
    receipt.outcome = Outcome::Missing(Missing::Commands);
    batch.schedule.finish(receipt)?;
    let resumed = batch.preview(&version, Some(1), &batch.schedule.pending());
    assert_eq!((resumed.runs, resumed.retry_attempts), (8, 1));
    assert_eq!(preview.pairs, resumed.pairs);
    let mut saved = save(&owner, &project, &batch)?;
    let mut encoded: serde_json::Value = serde_json::from_slice(&saved.body)?;
    assert_eq!(encoded["schedule"]["stopping_rule"], "all_arms_v1");
    encoded["schedule"]
        .as_object_mut()
        .ok_or("schedule")?
        .remove("stopping_rule");
    saved.body = serde_json::to_vec(&encoded)?;
    let previous = Batch::decode(&saved, &version)?;
    assert_eq!(previous.schedule, batch.schedule);
    encoded["schedule"]["stopping_rule"] = serde_json::json!("until_first_win");
    saved.body = serde_json::to_vec(&encoded)?;
    assert!(Batch::decode(&saved, &version).is_err());
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    Ok(())
}
