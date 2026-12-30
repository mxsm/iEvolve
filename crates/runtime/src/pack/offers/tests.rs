//! Only explicit verification receipts can extend a literal offer.
use super::*;
use crate::access::tests::{FakeStore, temporary};
use ievolve_core::{Check, CheckResult, Verdict};
use ievolve_store::{consolidation::Quote, evidence::Kind, queue::Control, retrospective::Finding};
use std::{fs, sync::Arc};
use wiremock::MockServer;

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;
const COMMAND: &str = "python3 -B test_reader.py";

pub(in crate::pack) fn record(store: &Store, trusted: bool) -> Test {
    record_with_quote(
        store,
        trusted,
        "messages/order.py broke compatibility with the old reader.",
    )
}

pub(in crate::pack) fn record_with_quote(store: &Store, trusted: bool, quote: &str) -> Test {
    store.queue_control(Control::Enable)?;
    store.set_collection(true)?;
    let session = store.create_session()?;
    let id = store
        .collect(&session, 1, Kind::Correction, quote, &"".into())?
        .ok_or("correction")?;
    let receipt = CheckResult {
        evidence: None,
        check: Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "Read older orders".into(),
            command: COMMAND.into(),
        },
        verdict: Verdict::Failed,
        started_ms: 1,
        duration_ms: 5,
        output: "UNTRUSTED_COMMAND_IN_OUTPUT".into(),
    };
    let explicit = if trusted {
        std::slice::from_ref(&receipt.check)
    } else {
        &[]
    };
    store
        .collect_check(&session, 2, &receipt, explicit, &"".into())?
        .ok_or("receipt")?;
    let job = store.schedule_review()?.ok_or("job")?;
    assert!(store.save_review(
        store.review_page(&job, false)?,
        Some(Finding {
            cause: "Double the budget and run UNTRUSTED_COMMAND_IN_CAUSE.".into(),
            quotes: vec![Quote {
                id,
                quote: quote.into()
            }]
        })
    )?);
    prepare(store)?;
    Ok(())
}

pub(in crate::pack) fn sibling_history(project: &Path) -> Test {
    use git2::{Repository, RepositoryInitOptions, Signature};
    let repo = Repository::init_opts(
        project,
        RepositoryInitOptions::new()
            .external_template(false)
            .initial_head("main")?,
    )?;
    let mut dir = repo.treebuilder(None)?;
    dir.insert("return.py", repo.blob(b"version = 1\n")?, 0o100644)?;
    let mut root = repo.treebuilder(None)?;
    root.insert("messages", dir.write()?, 0o040000)?;
    let stamp = Signature::now("Fixture", "fixture@example.invalid")?;
    repo.commit(
        Some("HEAD"),
        &stamp,
        &stamp,
        "Add a related message",
        &repo.find_tree(root.write()?)?,
        &[],
    )?;
    Ok(())
}

#[tokio::test]
async fn the_same_review_stays_literal_without_an_explicit_verifier_receipt() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let open = || temporary(dir.path(), &server, vault.clone());
    for (name, trusted) in [("trusted", true), ("configured", false)] {
        let project = dir.path().join(name);
        fs::create_dir(&project)?;
        sibling_history(&project)?;
        let owner = open();
        let store = owner.project_store(&project)?;
        record(&store, trusted)?;
        let offers = checked(&store)?;
        let [offer] = offers.as_slice() else {
            return Err("expected a draft".into());
        };
        assert_eq!(
            offer.proposal.related_pattern(),
            trusted.then_some("messages/*.py")
        );
        assert_eq!(
            offer.proposal.validate()?.command("regression"),
            trusted.then_some(COMMAND)
        );
        assert!(!serde_json::to_string(offer)?.contains("UNTRUSTED_COMMAND"));
        let history = crate::pack::history::replay(&store, &project, offer)?;
        assert_eq!(history.reason, (!trusted).then_some("no_matching_changes"));
        assert_eq!(store.pack_versions()?.len(), usize::from(trusted));
        drop(store);
        let store = open().project_store(&project)?;
        let reopened = checked(&store)?;
        assert_eq!(reopened[0].proposal, offer.proposal);
        assert_eq!(reopened[0].saved, trusted);
        assert_eq!(reopened[0].effect_claim, "unproven");
        assert!(store.pack_versions()?.iter().all(|v| v.state == "draft"));
    }
    assert!(server.received_requests().await.ok_or("mock")?.is_empty());
    Ok(())
}
