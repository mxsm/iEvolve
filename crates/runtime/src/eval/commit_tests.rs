use super::*;
use crate::access::tests::{FakeStore, temporary};
use git2::{Commit, Repository, RepositoryInitOptions, Signature};
use std::{fs, sync::Arc};
use wiremock::MockServer;

#[tokio::test]
async fn commit_import_separates_new_tests_from_the_fix_and_its_parent()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("project");
    let repo = Repository::init_opts(
        &project,
        RepositoryInitOptions::new()
            .external_template(false)
            .initial_head("main")?,
    )?;
    let author = Signature::now("Fixture", "fixture@example.invalid")?;
    let write = |code: &[u8], test: Option<&[u8]>, parents: &[&Commit<'_>]| {
        let mut tree = repo.treebuilder(None)?;
        tree.insert("cart.py", repo.blob(code)?, 0o100644)?;
        tree.insert("README", repo.blob(b"cart")?, 0o100644)?;
        tree.insert("credentials.json", repo.blob(b"{}")?, 0o100644)?;
        if let Some(test) = test {
            tree.insert("test_cart.py", repo.blob(test)?, 0o100644)?;
        }
        repo.commit(
            Some("HEAD"),
            &author,
            &author,
            "fixture",
            &repo.find_tree(tree.write()?)?,
            parents,
        )
    };
    let base = repo.find_commit(write(b"total=0", None, &[])?)?;
    let test = "from cart import total\nassert total == 1";
    let fix = repo.find_commit(write(b"total=1", Some(test.as_bytes()), &[&base])?)?;
    write(b"total=2", Some(b"later test"), &[&fix])?;
    fs::write(project.join("cart.py"), "uncommitted")?;
    fs::write(project.join("test_cart.py"), "local test")?;

    let server = MockServer::start().await;
    let access = temporary(dir.path(), &server, Arc::new(FakeStore::default()));
    let commit = fix.id().to_string();
    let prepare = |hidden: &[String]| {
        access.prepare_evaluation(
            &project,
            Class::Regression,
            Import::Commit {
                commit: &commit,
                goal: "Fix the cart total.",
                command: "python3 test_cart.py",
                hidden,
            },
        )
    };
    let problem = prepare(&["test_cart.py".into()])?.0;
    assert!(matches!(problem.origin, Origin::Commit(id) if id == commit));
    assert_eq!(
        problem.initial,
        Files::from([
            ("README".into(), "cart".into()),
            ("cart.py".into(), "total=0".into()),
        ])
    );
    assert_eq!(
        problem.reference,
        Files::from([("cart.py".into(), "total=1".into())])
    );
    assert_eq!(
        problem.hidden,
        Files::from([("test_cart.py".into(), test.into())])
    );
    for invalid in ["cart.py", "README", "missing.py"] {
        assert!(prepare(&[invalid.into()]).is_err(), "{invalid}");
    }
    Ok(())
}
