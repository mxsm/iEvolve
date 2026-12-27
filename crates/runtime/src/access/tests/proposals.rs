use super::*;
use ievolve_store::{consolidation::Quote, evidence::Kind, queue::Control, retrospective::Finding};

fn stage(access: &CloudAccess, project: &Path, text: &str, verified: bool) -> Result {
    let store = access.project_store(project)?;
    store.queue_control(Control::Enable)?;
    store.set_collection(true)?;
    let id = store
        .collect(
            &store.create_session()?,
            1,
            Kind::Correction,
            text,
            &"".into(),
        )?
        .ok_or("evidence")?;
    let job = store.schedule_review()?.ok_or("review")?;
    let finding = Finding {
        cause: "The empty input had no regression test.".into(),
        quotes: if verified {
            vec![Quote {
                id,
                quote: text.into(),
            }]
        } else {
            vec![]
        },
    };
    assert!(store.save_review(store.review_page(&job)?, Some(finding))?);
    crate::pack::offers::prepare(&store)?;
    Ok(())
}

#[tokio::test]
async fn supported_review_offers_only_one_static_pack_and_rejection_survives_restart() -> Result {
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let project = super::background_model::cart(tmp.path())?;
    let access = temporary(tmp.path(), &server, vault.clone());
    for (text, verified) in [
        ("cart.js had no test.", false),
        ("Two paths cart.js and total.js", true),
        ("../cart.js has an unsafe path.", true),
        ("It was overlooked.", true),
    ] {
        stage(&access, &project, text, verified)?;
        assert!(access.proposals(&project)?.is_empty());
    }
    stage(
        &access,
        &project,
        "cart.js lacks empty cart coverage.",
        true,
    )?;
    stage(
        &access,
        &project,
        "cart.js still misses the empty list.",
        true,
    )?;
    let packs = access.proposals(&project)?;
    let [only] = packs.as_slice() else {
        return Err("expected one validated pack".into());
    };
    let pack = only.proposal.validate()?;
    assert_eq!(pack.check_count(), 0);
    assert_eq!(pack.cases().len(), 2);
    assert!(pack.cases().iter().any(|c| !c.applies));
    assert_eq!(only.proposal.path, "cart.js");
    assert!(!project.join("SKILL.md").exists());
    assert!(access.project_store(&project)?.entries()?.is_empty());
    let other = tmp.path().join("other");
    fs::create_dir(&other)?;
    assert!(access.proposals(&other)?.is_empty());
    assert!(
        access
            .reject_proposal(&other, only.id, "different project")
            .is_err()
    );
    assert!(access.reject_proposal(&project, only.id, "").is_err());
    access.reject_proposal(&project, only.id, "Already tested in a separate suite.")?;
    let reopened = temporary(tmp.path(), &server, vault.clone());
    stage(
        &reopened,
        &project,
        "cart.js has a different explanation.",
        true,
    )?;
    assert!(reopened.proposals(&project)?.is_empty());
    let rejected = reopened.pack_rejections(&project)?;
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0].reason, "Already tested in a separate suite.");
    assert_eq!(rejected[0].key, only.proposal.key);
    assert_eq!(vault.reads.load(Ordering::SeqCst), 0);
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    Ok(())
}
