use super::*;
use crate::{
    access::tests::{FakeStore, temporary},
    eval::approval_fixture,
};
use std::{fs, sync::Arc};
use wiremock::MockServer;
type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn pack(owner: &CloudAccess, project: &Path) -> Test<Version> {
    fs::create_dir(project)?;
    let folder =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/packs/external-message-compat");
    Ok(owner.add_pack(project, &folder)?)
}

#[cfg(feature = "live")]
#[tokio::test]
#[ignore = "Manual terminal exercise with synthetic receipts and a temporary project"]
async fn review_a_sample_in_a_real_terminal() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let owner = temporary(dir.path(), &server, Arc::new(FakeStore::default()));
    let project = dir.path().join("example");
    let version = pack(&owner, &project)?;
    approval_fixture(&owner, &project, &version, true)?;
    eprintln!(
        "Interactive demonstration with synthetic evaluation receipts. No model will be called."
    );
    let trial = owner.approve_pack(&project, &version.id, Some(version.version))?;
    assert_eq!(trial.state, "canary");
    assert_eq!(owner.project_store(&project)?.active_packs()?, [trial]);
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
async fn a_private_report_is_required_and_a_newer_incomplete_run_voids_the_decision() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let open = || temporary(dir.path(), &server, vault.clone());
    let owner = open();
    let project = dir.path().join("review");
    let other = dir.path().join("second");
    let version = pack(&owner, &project)?;
    let second = pack(&owner, &other)?;
    let preview =
        |access: &CloudAccess, path: &Path| access.preview_decision(path, &version.id, None, false);
    assert!(preview(&owner, &project).is_err());
    approval_fixture(&owner, &project, &version, false)?;
    assert!(preview(&owner, &project).is_err());
    approval_fixture(&owner, &project, &version, true)?;
    approval_fixture(&owner, &other, &second, true)?;
    let first = preview(&owner, &project)?;
    assert!(first.previous.is_none());
    assert_eq!(
        first.commands,
        [(
            "replay-old-messages".into(),
            "python3 -m unittest tests.test_compatibility".into()
        )]
    );
    assert_eq!(first.report.receipts.len(), 16);
    {
        let rows = owner.desktop_packs(
            &owner.project_store(&project)?,
            &"synthetic-redaction-mask".into(),
        )?;
        let row = rows.first().ok_or("no pack")?;
        let view: serde_json::Value = serde_json::from_str(&row.evaluation)?;
        assert_eq!(view["pairs"], serde_json::to_value(&first.report.pairs)?);
        assert_eq!(view["pairs"]["planned"], 4);
        assert_eq!(view["pairs"]["attainable"], false);
        assert!(view.get("receipts").is_none() && view.get("tasks").is_none());
        let mut review = Vec::new();
        terminal::review(&mut review, &project, &first)?;
        let review = String::from_utf8(review)?;
        assert!(review.contains("0.0625") && review.contains("Non-ties 0"));
    }
    assert!(owner.commit_decision(&other, &first).is_err());
    assert!(owner.project_store(&other)?.active_packs()?.is_empty());
    approval_fixture(&owner, &project, &version, true)?;
    assert!(owner.commit_decision(&project, &first).is_err());
    let fresh = preview(&owner, &project)?;
    let approved = owner.commit_decision(&project, &fresh)?;
    assert_eq!(approved.state, "canary");
    assert_eq!(approved.effect_claim, "unproven");
    assert!(owner.commit_decision(&project, &fresh).is_err());
    assert_eq!(open().project_store(&project)?.active_packs()?, [approved]);
    approval_fixture(&owner, &project, &version, false)?;
    assert!(open().project_store(&project)?.active_packs()?.is_empty());
    assert!(preview(&owner, &project).is_err());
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
async fn only_the_selected_canary_can_be_confirmed_after_three_real_task_keys() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let owner = temporary(dir.path(), &server, Arc::new(FakeStore::default()));
    let project = dir.path().join("review");
    let version = pack(&owner, &project)?;
    test_canary(&owner, &project, &version)?;
    let confirm = || owner.preview_decision(&project, &version.id, None, true);
    for key in ["one", "one", "two", "three"] {
        assert!(confirm().is_err());
        owner.project_store(&project)?.record_pack_trial(
            &version.id,
            1,
            &version.content_sha,
            key,
        )?;
    }
    let ready = confirm()?;
    assert_eq!(ready.uses, 3);
    assert_eq!(owner.commit_decision(&project, &ready)?.state, "active");
    assert!(confirm().is_err());
    assert!(owner.commit_decision(&project, &ready).is_err());
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    Ok(())
}
