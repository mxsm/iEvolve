use super::*;
use ievolve_store::{consolidation::Quote, evidence::Kind, queue::Control, retrospective::Finding};

pub(super) fn stage(access: &CloudAccess, project: &Path, text: &str, verified: bool) -> Result {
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
    assert!(store.save_review(store.review_page(&job, false)?, Some(finding))?);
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
    commit(&project, "cart.js", "return 0;\n")?;
    {
        use crate::pack::practice::{self, Trial};
        let store = access.project_store(&project)?;
        let job = practice::schedule(&store, &project)?.ok_or("practice")?;
        let trial = Trial::load(&store, &project, &job)?;
        let evidence = trial.answer().ok_or("answer")?;
        assert!(Trial::begin(&store, &job, &trial.binding())?);
        assert!(trial.save(&store, &evidence)?);
    }
    let packs = access.proposals(&project)?;
    let [only] = packs.as_slice() else {
        return Err("expected one validated pack".into());
    };
    let pack = only.proposal.validate()?;
    assert_eq!(serde_json::to_value(only)?["effect_claim"], "unproven");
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
    assert_eq!(
        reopened.project_store(&project)?.pack_versions()?[0].state,
        "rejected"
    );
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

pub(super) fn commit(project: &Path, file: &str, text: &str) -> Result<String> {
    use git2::{Repository, RepositoryInitOptions, Signature};
    let repo = if project.join(".git").exists() {
        Repository::open(project)?
    } else {
        Repository::init_opts(
            project,
            RepositoryInitOptions::new()
                .external_template(false)
                .initial_head("main")?,
        )?
    };
    let head = repo
        .head()
        .ok()
        .map(|head| head.peel_to_commit())
        .transpose()?;
    let base = head.as_ref().map(|c| c.tree()).transpose()?;
    let mut tree = repo.treebuilder(base.as_ref())?;
    tree.insert(file, repo.blob(text.as_bytes())?, 0o100644)?;
    let stamp = Signature::now("Fixture", "fixture@example.invalid")?;
    Ok(repo
        .commit(
            Some("HEAD"),
            &stamp,
            &stamp,
            "example",
            &repo.find_tree(tree.write()?)?,
            &head.iter().collect::<Vec<_>>(),
        )?
        .to_string())
}

#[tokio::test]
async fn history_distinguishes_misses_and_suspect_hits_without_a_model() -> Result {
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let project = super::background_model::cart(tmp.path())?;
    let access = temporary(tmp.path(), &server, Arc::new(FakeStore::default()));
    stage(&access, &project, "cart.js has no regression test.", true)?;
    assert!(access.proposals(&project)?.is_empty());
    let miss = commit(&project, "other.js", "return 1;\n")?;
    let entries = access.pack_history(&project)?;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].reason, Some("no_matching_changes"));
    let suspect = commit(&project, "cart.js", "// placeholder\n")?;
    assert_eq!(
        access.pack_history(&project)?[0].reason,
        Some("only_cosmetic_matches")
    );
    assert!(access.proposals(&project)?.is_empty());
    assert!(
        access
            .reject_proposal(&project, entries[0].id, "reject")
            .is_err()
    );
    let hit = commit(&project, "cart.js", "return 0;\n")?;
    let report = access.pack_history(&project)?;
    let [entry] = report.as_slice() else {
        return Err("one report".into());
    };
    assert_eq!(entry.reason, None);
    assert_eq!(
        entry
            .changes
            .iter()
            .map(|c| (&c.commit, c.applies, c.suspicious))
            .collect::<Vec<_>>(),
        [
            (&hit, true, false),
            (&suspect, true, true),
            (&miss, false, false)
        ]
    );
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
async fn only_successful_history_saves_a_draft_and_damage_blocks_practice() -> Result {
    use crate::pack::{offers, practice};
    use sha2::{Digest, Sha256};

    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let project = super::background_model::cart(tmp.path())?;
    let vault = Arc::new(FakeStore::default());
    let access = temporary(tmp.path(), &server, vault.clone());
    stage(&access, &project, "cart.js missed a regression.", true)?;
    let offer = offers::checked(&access.project_store(&project)?)?
        .pop()
        .ok_or("offer")?;
    let bytes = serde_json::to_vec(&offer.proposal.source)?;
    let hash = hex::encode(Sha256::digest(&bytes));
    let blob = access
        .consent
        .state_root(&project, false)?
        .join("blobs")
        .join(&hash);
    commit(&project, "cart.js", "// placeholder\n")?;
    assert!(access.pack_history(&project)?[0].reason.is_some());
    assert!(!blob.try_exists()?);
    commit(&project, "cart.js", "return 1;\n")?;
    access
        .project_store(&project)?
        .queue_control(Control::Disable)?;
    assert!(access.pack_history(&project)?[0].reason.is_none());
    assert!(!blob.try_exists()?);
    access
        .project_store(&project)?
        .queue_control(Control::Enable)?;
    let history = access.pack_history(&project)?;
    assert_eq!(
        serde_json::to_value(&history[0])?["effect_claim"],
        "unproven"
    );
    assert!(blob.try_exists()?);
    let reopened = temporary(tmp.path(), &server, vault);
    let store = reopened.project_store(&project)?;
    let versions = store.pack_versions()?;
    let [draft] = versions.as_slice() else {
        return Err("expected one saved draft".into());
    };
    assert_eq!(draft.offer_id, Some(offer.id));
    assert_eq!(draft.review_id, Some(offer.proposal.review));
    assert_eq!(draft.content_sha, hash);
    assert_eq!(draft.state, "draft");
    assert_eq!(store.pack_content(&draft.id, 1)?, bytes);
    let job = practice::schedule(&store, &project)?.ok_or("practice")?;
    assert_eq!(store.pack_versions()?, versions);
    fs::write(&blob, b"damaged")?;
    assert!(practice::Trial::load(&store, &project, &job).is_err());
    drop(store);
    assert!(reopened.pack_history(&project).is_err());
    assert_eq!(fs::read(&blob)?, b"damaged");
    Ok(())
}

#[tokio::test]
async fn an_older_practiced_offer_recovers_its_passing_wording_once() -> Result {
    use ievolve_store::practice::Verdict;

    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let project = super::background_model::cart(tmp.path())?;
    let access = temporary(tmp.path(), &server, Arc::new(FakeStore::default()));
    stage(&access, &project, "cart.js missed a regression.", true)?;
    // Earlier releases recorded attempts, but had no version or bundle.
    {
        let store = access.project_store(&project)?;
        let id = store.pack_proposals()?[0].id;
        for verdict in [Verdict::EvidenceMismatch, Verdict::Passed] {
            let job = store.schedule_practice(id)?.ok_or("practice")?;
            let ticket = store.practice_ticket(&job)?.ok_or("ticket")?;
            assert!(store.begin_practice(&ticket)?);
            assert!(store.finish_practice(&ticket, verdict)?);
        }
    }
    assert!(access.proposals(&project)?.is_empty());
    assert!(access.project_store(&project)?.pack_versions()?.is_empty());
    commit(&project, "cart.js", "return 1;\n")?;
    let restored = access.proposals(&project)?.pop().ok_or("offer")?;
    assert!(restored.proposal.source.policy.contains("version = 2\n"));
    assert_eq!(
        access.pack_history(&project)?[0].practice,
        Some(Verdict::Passed)
    );
    let store = access.project_store(&project)?;
    let versions = store.pack_versions()?;
    let [saved] = versions.as_slice() else {
        return Err("expected one recovered version".into());
    };
    assert_eq!(saved.state, "practiced");
    assert_eq!(saved.version, 2);
    assert_eq!(
        store.pack_content(&saved.id, 2)?,
        serde_json::to_vec(&restored.proposal.source)?
    );
    Ok(())
}
