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
        let results: Vec<serde_json::Value> = serde_json::from_str(
            trial
                .prompt()
                .and_then(|s| s.lines().last())
                .ok_or("host results")?,
        )?;
        let evidence = results
            .iter()
            .find(|e| e["before"] == "failed")
            .ok_or("missing test")?;
        assert!(Trial::begin(&store, &job, &trial.binding())?);
        assert!(trial.save(&store, &evidence.to_string())?);
    }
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
