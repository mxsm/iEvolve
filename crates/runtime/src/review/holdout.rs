use super::*;
use crate::{
    Action, DEFAULT_LIMITS,
    access::tests::{FakeStore, temporary},
};
use git2::{Repository, RepositoryInitOptions, Signature, Time};
use ievolve_store::{
    credentials::Credentials,
    eval::{Class, Split, commit_key},
};
use std::fs;
use wiremock::MockServer;

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

// Fixed metadata gives independent repositories exactly the same commit IDs.
pub(crate) fn commits(project: &Path, head: &str) -> Test<[String; 3]> {
    let repo = Repository::init_opts(
        project,
        RepositoryInitOptions::new()
            .external_template(false)
            .initial_head(head)?,
    )?;
    let author = Signature::new(
        "Fixture",
        "fixture@example.invalid",
        &Time::new(1_700_000_000, 0),
    )?;
    let mut tree = repo.treebuilder(None)?;
    tree.insert("other.js", repo.blob(b"untouched")?, 0o100644)?;
    let save = |id, parents: &[&git2::Commit<'_>]| {
        repo.commit(
            None,
            &author,
            &author,
            "fixture",
            &repo.find_tree(id)?,
            parents,
        )
    };
    let root = repo.find_commit(save(tree.write()?, &[])?)?;
    tree.insert("cart.js", repo.blob(b"return 1;")?, 0o100644)?;
    let held = repo.find_commit(save(tree.write()?, &[&root])?)?;
    tree.insert("cart.js", repo.blob(b"return 2;")?, 0o100644)?;
    let tip = save(tree.write()?, &[&held])?;
    repo.reference("refs/heads/main", held.id(), false, "fixture")?;
    repo.reference("refs/heads/next", tip, false, "fixture")?;
    Ok([root.id(), held.id(), tip].map(|id| id.to_string()))
}

#[tokio::test]
async fn explicit_review_cannot_dispatch_a_removed_holdout_or_its_child() -> Test {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    let [_, held, tip] = commits(&project, "main")?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(crate::access::NAME, &"synthetic-only-credential".into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&project, true)?;
    {
        let store = access.project_store(&project)?;
        let task = store.save_evaluation(
            Split::Holdout,
            Class::Positive,
            &commit_key(&held),
            &"a".repeat(64),
            b"fixture",
        )?;
        store.remove_evaluation(task.id)?;
    }
    let review = |target| {
        access.act(
            &project,
            Action::Review {
                target,
                limits: DEFAULT_LIMITS,
                record: None,
            },
            |_| Ok(()),
        )
    };
    for target in [
        ReviewTarget::Commit("HEAD".into()),
        ReviewTarget::Commit(held[..10].to_ascii_uppercase()),
        ReviewTarget::Commit(tip),
        ReviewTarget::Branch {
            branch: "next".into(),
            base: "main".into(),
        },
    ] {
        assert!(
            review(target)
                .await
                .is_err_and(|e| e.code == "review_unavailable")
        );
    }
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    fs::write(project.join("other.js"), "untouched")?;
    fs::write(project.join("cart.js"), "return 1;")?;
    review(ReviewTarget::Working).await?;
    Ok(())
}
