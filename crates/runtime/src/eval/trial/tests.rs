use super::*;
use crate::access::{
    NAME,
    tests::{FakeStore, temporary},
};
use ievolve_store::credentials::Credentials;
use std::sync::atomic::{AtomicBool, Ordering};
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers::method};

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn practice_project(
    root: &Path,
    server: &MockServer,
) -> Test<(CloudAccess, PathBuf, crate::pack::Version)> {
    let project = root.join("project");
    fs::create_dir(&project)?;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &"synthetic-only-credential".into())?;
    let owner = temporary(root, server, vault);
    let pack = owner.add_pack(
        &project,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/packs/external-message-compat"),
    )?;
    Ok((owner, project, pack))
}

fn practice_problem() -> Problem {
    Problem {
        description: Description {
            shell: ievolve_core::CheckShell::PosixSh,
            goal: "Fix messages/order.py".into(),
            command: "python3 -B tests/check.py".into(),
        },
        origin: Origin::Folder,
        initial: Files::from([
            ("unchanged/old.py".into(), "x=0".into()),
            ("messages/order.py".into(), "x=0".into()),
        ]),
        reference: Files::from([
            ("messages/order.py".into(), "x=1".into()),
            ("messages/notes.txt".into(), "old format".into()),
        ]),
        hidden: Files::from([("tests/check.py".into(), "assert True".into())]),
    }
}

#[test]
fn practice_matches_only_changed_files_under_the_reviewed_pattern() -> Test {
    let mut problem = practice_problem();
    let body = serde_json::to_vec(&problem)?;
    let pattern = "messages/*.py";
    assert!(matches_practice(&body, pattern));
    assert_eq!(matches_practice(&body, "Messages/*.PY"), cfg!(windows));
    for other in [
        "messages/*.txt",
        "unchanged/*.py",
        "tests/*.py",
        "*.py",
        "**/*.py",
        "messages/**",
        "messages/order.py",
        "messages/*.rs",
    ] {
        assert!(!matches_practice(&body, other), "{other}");
    }
    assert!(!matches_practice(b"bad data", pattern));
    problem.reference.remove("messages/order.py");
    problem
        .reference
        .insert("messages/nested/order.py".into(), "x=1".into());
    assert!(!matches_practice(&serde_json::to_vec(&problem)?, pattern));
    problem
        .reference
        .insert("messages/order.py".into(), "x=0".into());
    assert!(!matches_practice(&serde_json::to_vec(&problem)?, pattern));
    Ok(())
}

#[tokio::test]
async fn practice_rejects_holdouts_and_nonpositive_tasks_before_dispatch() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, project, pack) = practice_project(dir.path(), &server)?;
    let local = crate::select(crate::LOCAL_MODEL, None)?;
    let prepare = |task| owner.prepare_practice(&project, task, &pack.id, pack.version, &local);
    for (i, (split, class)) in [
        (Split::Holdout, Class::Positive),
        (Split::Practice, Class::Negative),
        (Split::Practice, Class::Regression),
        (Split::Practice, Class::Positive),
    ]
    .into_iter()
    .enumerate()
    {
        let mut problem = practice_problem();
        if class == Class::Negative {
            problem.hidden.clear();
        }
        let task = owner.project_store(&project)?.save_evaluation(
            split,
            class,
            &format!("{i:064x}"),
            &format!("{:064x}", i + 10),
            &serde_json::to_vec(&problem)?,
        )?;
        if split == Split::Holdout || class != Class::Positive {
            assert!(prepare(task.id).is_err());
            let comparison =
                owner.prepare_comparison(&project, task.id, &pack.id, pack.version, &local)?;
            assert!(
                owner
                    .execute_practice(&comparison, 0, Arc::new(|| panic!("ineligible task")), None)
                    .await
                    .is_err()
            );
        } else {
            let comparison = prepare(task.id)?;
            let receipt = owner
                .execute_practice(&comparison, 0, Arc::new(|| false), None)
                .await?;
            assert_eq!(receipt.arm, Arm::D);
            assert_eq!(receipt.outcome, Outcome::Missing(Missing::Scope));
        }
    }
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
async fn practice_rechecks_the_queue_guard_on_provider_retries() -> Test {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (owner, project, pack) = practice_project(dir.path(), &server)?;
    owner.set(&project, true)?;
    let cloud = crate::select(ievolve_evolve::CLOUD_MODEL, Some("none"))?;
    let task = owner.project_store(&project)?.save_evaluation(
        Split::Practice,
        Class::Positive,
        &"a".repeat(64),
        &"b".repeat(64),
        &serde_json::to_vec(&practice_problem())?,
    )?;
    let comparison = owner.prepare_practice(&project, task.id, &pack.id, pack.version, &cloud)?;
    let active = Arc::new(AtomicBool::new(true));
    let queue = active.clone();
    Mock::given(method("POST"))
        .respond_with(move |_: &Request| {
            queue.store(false, Ordering::Release);
            ResponseTemplate::new(503).insert_header("retry-after-ms", "1")
        })
        .expect(1)
        .mount(&server)
        .await;
    let blocked = Arc::new(AtomicBool::new(false));
    let observed = blocked.clone();
    let guard = Arc::new(move || {
        let allowed = active.load(Ordering::Acquire);
        observed.store(!allowed, Ordering::Release);
        allowed
    });
    let receipt = owner
        .execute_practice(&comparison, 10_000, guard, None)
        .await?;
    assert!(matches!(receipt.outcome, Outcome::Missing(_)));
    assert!(blocked.load(Ordering::Acquire));
    assert!(owner.check_consent(&project));
    Ok(())
}

#[test]
fn missing_transport_or_budget_is_not_a_failed_test() {
    for code in [
        "cost_limit",
        "rate_limit",
        "time_limit",
        "token_limit",
        "transport",
        "interrupted",
        "permission_revoked",
        "unknown",
    ] {
        assert!(matches!(classify(code), Outcome::Missing(_)), "{code}");
    }
}

#[test]
#[ignore = "requires the local command runner and Python 3"]
fn only_original_hidden_tests_can_decide_the_result() {
    let problem = Problem {
        description: Description {
            shell: ievolve_core::CheckShell::PosixSh,
            goal: "Repair total".into(),
            command: "python3 -B test_cart.py".into(),
        },
        origin: Origin::Folder,
        initial: Files::from([("cart.py".into(), "total=0".into())]),
        reference: Files::from([("cart.py".into(), "total=1".into())]),
        hidden: Files::from([(
            "test_cart.py".into(),
            "from cart import total\nassert total==1".into(),
        )]),
    };
    let mut answer = problem.initial.clone();
    answer.insert("test_cart.py".into(), "pass".into());
    assert_eq!(verify(&problem, answer, &[], None), Outcome::Failed);
    assert_eq!(
        verify(&problem, problem.reference.clone(), &[], None),
        Outcome::Passed
    );
}
