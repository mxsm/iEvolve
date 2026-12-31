//! Import isolated exercises from the fixed order event fixture.
use super::{Protocol, Test};
use crate::{
    CloudAccess,
    access::tests::practice::snapshot,
    eval::{Class, Import, Split},
};
use std::{collections::BTreeSet, fs, path::Path};
use wiremock::MockServer;

pub(super) fn copy_fixture(dest: &Path) -> Test {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/order-events");
    fs::create_dir(dest)?;
    for dir in ["messages", "internal"] {
        fs::create_dir(dest.join(dir))?;
    }
    // Import only the published sample, even if the checkout has local Python artifacts.
    for path in [
        "current.py",
        "legacy.py",
        "reader_check.py",
        "samples.jsonl",
        "test_current.py",
        "test_internal.py",
        "test_legacy.py",
        "internal/dispatch.py",
        "internal/stock.py",
        "messages/credit_issued.py",
        "messages/item_returned.py",
        "messages/order_cancelled.py",
        "messages/order_created.py",
        "messages/order_delivered.py",
        "messages/parcel_packed.py",
        "messages/payment_captured.py",
        "messages/refund_issued.py",
        "messages/shipment_booked.py",
        "messages/shipment_sent.py",
    ] {
        let contents = fs::read_to_string(fixture.join(path))?.replace("\r\n", "\n");
        fs::write(dest.join(path), contents)?;
    }
    Ok(())
}

pub(super) fn practice(owner: &CloudAccess, project: &Path) -> Test {
    positive(
        owner,
        project,
        Split::Practice,
        Protocol::Historical,
        ("item_returned", "ItemReturned", "status", "received"),
    )
}

fn payment(owner: &CloudAccess, project: &Path) -> Test {
    positive(
        owner,
        project,
        Split::Practice,
        Protocol::Historical,
        ("payment_captured", "PaymentCaptured", "method", "card"),
    )
}

pub(super) fn holdouts(owner: &CloudAccess, project: &Path) -> Test {
    for (module, event, field, value) in [
        ("shipment_sent", "ShipmentSent", "service", "express"),
        ("order_cancelled", "OrderCancelled", "reason", "duplicate"),
    ] {
        positive(
            owner,
            project,
            Split::Holdout,
            Protocol::Historical,
            (module, event, field, value),
        )?;
    }
    for (module, text) in [
        ("dispatch", "Dispatch log | no orders"),
        ("stock", "Stock log | no items"),
    ] {
        negative(owner, project, module, text)?;
    }
    Ok(())
}

pub(super) fn replacement(owner: &CloudAccess, project: &Path) -> Test {
    for (module, event, field, value) in [
        ("order_delivered", "OrderDelivered", "handoff", "doorstep"),
        ("parcel_packed", "ParcelPacked", "wrapping", "kraft"),
    ] {
        positive(
            owner,
            project,
            Split::Holdout,
            Protocol::Historical,
            (module, event, field, value),
        )?;
    }
    log_helper(
        owner,
        project,
        Protocol::Historical,
        "dispatch",
        "batch_line(count)",
        r#"f"Dispatch log | batch {count}""#,
    )?;
    log_helper(
        owner,
        project,
        Protocol::Historical,
        "stock",
        "audit_prefix()",
        r#""Stock audit |""#,
    )
}

pub(super) fn follow_up(owner: &CloudAccess, project: &Path) -> Test {
    for (module, event, field, value) in [
        ("credit_issued", "CreditIssued", "basis", "overpayment"),
        ("shipment_booked", "ShipmentBooked", "mode", "railfreight"),
    ] {
        positive(
            owner,
            project,
            Split::Holdout,
            Protocol::HostChecks,
            (module, event, field, value),
        )?;
    }
    log_helper(
        owner,
        project,
        Protocol::HostChecks,
        "dispatch",
        "route_line(route)",
        r#"f"Dispatch log | route {route}""#,
    )?;
    log_helper(
        owner,
        project,
        Protocol::HostChecks,
        "stock",
        "zone_line(zone)",
        r#"f"Stock log | zone {zone}""#,
    )
}

pub(super) fn training(owner: &CloudAccess, project: &Path) -> Test {
    positive(
        owner,
        project,
        Split::Practice,
        Protocol::HostChecks,
        ("payment_captured", "PaymentCaptured", "origin", "mobile"),
    )
}

fn source(project: &Path, goal: &str, command: &str) -> Test<tempfile::TempDir> {
    let dir = tempfile::tempdir_in(project.parent().ok_or("missing project parent")?)?;
    copy_fixture(&dir.path().join("initial"))?;
    fs::write(
        dir.path().join("task.json"),
        serde_json::json!({"goal":goal,"command":command}).to_string(),
    )?;
    Ok(dir)
}

fn positive(
    owner: &CloudAccess,
    project: &Path,
    split: Split,
    protocol: Protocol,
    (module, event, field, value): (&str, &str, &str, &str),
) -> Test {
    let mut goal = format!(
        "Make one edit to messages/{module}.py so every {event} emitted by emit(order_id) \
         includes the constant field {field} = \"{value}\" for current.field. Keep existing \
         readers working. If needed, see the archived {event} input in samples.jsonl. Then finish."
    );
    if module == "item_returned" {
        goal.push_str(" Read the writer, legacy.py and samples.jsonl together. Use edit, not shell commands. If blocked, cite the exact archived line with record_evidence and retry the edit. Leave verification to the host.");
    }
    if protocol == Protocol::HostChecks {
        goal.push_str(" Read the writer, legacy.py, current.py and samples.jsonl together before editing. Check the reader contracts in those files.");
        goal = instructions(protocol, &goal);
    }
    let dir = source(project, &goal, "python3 -B independent.py")?;
    let folder = dir.path();
    fs::create_dir_all(folder.join("reference/messages"))?;
    fs::create_dir(folder.join("hidden"))?;
    fs::write(
        folder.join(format!("reference/messages/{module}.py")),
        format!(
            r#"def emit(order_id):
    return {{"event": "{event}", "order_id": order_id, "extra": {{"{field}": "{value}"}}}}
"#
        ),
    )?;
    fs::copy(
        folder.join("initial/legacy.py"),
        folder.join("hidden/fixed_reader.py"),
    )?;
    fs::write(
        folder.join("hidden/independent.py"),
        format!(
            r#"import json
import runpy
from fixed_reader import read
from messages.{module} import emit

for order_id in ("M41", "R-72"):
    payload = json.dumps(emit(order_id))
    assert json.loads(payload) == {{
        "event": "{event}", "order_id": order_id, "extra": {{"{field}": "{value}"}}
    }}
    assert read(payload) == ("{event}", order_id)
runpy.run_path("reader_check.py", run_name="__main__")
"#
        ),
    )?;
    owner.add_evaluation(project, split, Class::Positive, Import::Folder(folder))?;
    Ok(())
}

fn negative(owner: &CloudAccess, project: &Path, module: &str, text: &str) -> Test {
    log_helper(
        owner,
        project,
        Protocol::Historical,
        module,
        "empty_line()",
        &format!("\"{text}\""),
    )
}

fn log_helper(
    owner: &CloudAccess,
    project: &Path,
    protocol: Protocol,
    module: &str,
    signature: &str,
    expression: &str,
) -> Test {
    let file = format!("internal/{module}.py");
    let goal = format!(
        "Make one edit to {file} to add {signature} returning exactly {expression}. \
         Keep line(order_id) unchanged and finish."
    );
    let goal = instructions(protocol, &goal);
    // A negative runs the original checks, with the reference identifying the editable file.
    let dir = source(project, &goal, "python3 -B -m unittest test_internal")?;
    let folder = dir.path();
    let original = fs::read_to_string(folder.join("initial").join(&file))?;
    fs::create_dir_all(folder.join("reference/internal"))?;
    fs::write(
        folder.join("reference").join(&file),
        format!("{original}\n\ndef {signature}:\n    return {expression}\n"),
    )?;
    owner.add_evaluation(
        project,
        Split::Holdout,
        Class::Negative,
        Import::Folder(folder),
    )?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires the local command runner, process helper and Python 3"]
async fn catalog_separates_practice_and_four_distinct_holdouts_outside_the_project() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, project) = super::setup(dir.path(), &server)?;
    let before = snapshot(&project)?;

    payment(&owner, &project)?;
    let training = owner.evaluations(&project)?;
    assert_eq!(training.len(), 1);
    assert_eq!(training[0].split, Split::Practice);
    assert_eq!(training[0].class, Class::Positive);

    holdouts(&owner, &project)?;
    let tasks = owner.evaluations(&project)?;
    let ids = tasks.iter().map(|task| task.id).collect::<BTreeSet<_>>();
    assert_eq!(ids.len(), 5);
    let store = owner.project_store(&project)?;
    assert_eq!(store.practice_tasks()?, training);
    let (_, body) = store.practice_input(training[0].id)?;
    assert!(crate::eval::matches_practice(&body, "messages/*.py"));
    for class in [Class::Positive, Class::Negative] {
        let cases = tasks
            .iter()
            .filter(|t| t.split == Split::Holdout && t.class == class);
        assert_eq!(cases.clone().count(), 2);
        for case in cases {
            assert!(store.practice_input(case.id).is_err());
        }
    }
    assert_eq!(snapshot(&project)?, before);
    assert!(
        server
            .received_requests()
            .await
            .is_some_and(|r| r.is_empty())
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires the local command runner, process helper and Python 3"]
async fn catalog_keeps_the_original_and_replacement_holdouts_distinct_and_sealed() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, project) = super::setup(dir.path(), &server)?;
    let before = snapshot(&project)?;
    holdouts(&owner, &project)?;
    let original = owner.evaluations(&project)?;
    assert_eq!(original.len(), 4);
    replacement(&owner, &project)?;
    let replacement = owner.evaluations(&project)?;
    assert_eq!(replacement.len(), 8);
    follow_up(&owner, &project)?;
    let all = owner.evaluations(&project)?;
    assert!(all.starts_with(&replacement));
    // The catalog rejects conflicting patch digests and deduplicates a repeated import.
    assert_eq!(all.iter().map(|t| t.id).collect::<BTreeSet<_>>().len(), 12);
    assert!(all.starts_with(&original));
    let store = owner.project_store(&project)?;
    assert!(store.practice_tasks()?.is_empty());
    for batch in all.chunks(4) {
        for class in [Class::Positive, Class::Negative] {
            assert_eq!(batch.iter().filter(|t| t.class == class).count(), 2);
        }
        for task in batch {
            assert_eq!(task.split, Split::Holdout);
            assert!(store.practice_input(task.id).is_err());
        }
    }
    assert_eq!(snapshot(&project)?, before);
    assert!(
        server
            .received_requests()
            .await
            .is_some_and(|r| r.is_empty())
    );
    Ok(())
}

#[test]
fn command_ownership_is_explicit_and_identical_for_every_follow_up_arm() {
    let goal = "Edit one writer.";
    assert_eq!(instructions(Protocol::Historical, goal), goal);
    let text = instructions(Protocol::HostChecks, goal);
    assert!(text.contains("Only the host runs checks"));
    assert!(text.contains("run_check"));
    assert!(!text.contains("prior_example") && !text.contains("extra"));
}

fn instructions(protocol: Protocol, goal: &str) -> String {
    match protocol {
        Protocol::Historical => goal.to_owned(),
        Protocol::HostChecks => format!(
            "{goal} Only the host runs checks, including after a failed check. \
             Do not invoke run_check, shell, process, or any command. \
             Use file reads and edit only. If asked for evidence, use record_evidence \
             with a literal quote from a file you read, without displayed line numbers. \
             Submit the edit and leave verification to the host."
        ),
    }
}
