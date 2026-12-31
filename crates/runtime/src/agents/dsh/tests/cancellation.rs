use super::*;
use std::cell::Cell;

fn attempt() -> Attempt {
    Attempt {
        stop: "end_turn".into(),
        trace: vec![],
        status: ievolve_commands::Update {
            status: Some(0),
            unsupported: false,
            output: String::new(),
        },
        changes: vec![("tests/cart.sh".into(), "true\n".into())],
    }
}

fn check(name: &str, command: &str) -> Check {
    Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: name.into(),
        command: command.into(),
    }
}

fn original() -> Files {
    vec![("tests/cart.sh".into(), "false\n".into())]
}

#[test]
fn the_wrong_shell_cannot_dispatch_either_view_of_an_external_proposal() -> Test {
    use ievolve_core::CheckShell;
    let tmp = tempfile::tempdir()?;
    let access = isolated(tmp.path())?;
    let project = tmp.path().join("project");
    fs::create_dir(&project)?;
    let before = review::DISPATCHES.get();
    let mut required = check("portable", "exit 0");
    required.shell = match CheckShell::native() {
        CheckShell::PowerShell => CheckShell::PosixSh,
        CheckShell::PosixSh => CheckShell::PowerShell,
    };
    let result = access.evaluate_cancellable(
        &project,
        original(),
        attempt(),
        Usage::default(),
        review::Checks {
            required: std::slice::from_ref(&required),
            tools: &[],
            deadline: Instant::now() + Duration::from_secs(30),
        },
        &|| false,
    )?;
    assert_eq!(result.verdict(), Verdict::NotVerified);
    assert_eq!(result.results.len(), 1);
    let first = &result.results[0];
    assert_eq!(first.check, required);
    assert!(first.output.contains("shell_mismatch"));
    assert!(first.evidence.is_none());
    assert_eq!(review::DISPATCHES.get(), before);
    assert!(result.receipt(&access, "pi")?.accept(&access).is_err());
    Ok(())
}

#[test]
fn cancellation_or_expiry_before_the_first_check_requires_no_backend() -> Test {
    for cancelled in [false, true] {
        let tmp = tempfile::tempdir()?;
        let access = isolated(tmp.path())?;
        let project = tmp.path().join("project");
        fs::create_dir(&project)?;
        let before = review::DISPATCHES.get();
        let checks = [check("check", "true")];
        let result = access.evaluate_cancellable(
            &project,
            original(),
            attempt(),
            Usage::default(),
            review::Checks {
                required: &checks,
                tools: &[],
                deadline: Instant::now() + Duration::from_secs(if cancelled { 30 } else { 0 }),
            },
            &|| cancelled,
        )?;
        assert_eq!(result.verdict(), Verdict::NotVerified);
        assert_eq!(
            result.attempt().stop,
            if cancelled { "cancelled" } else { "time_limit" }
        );
        assert!(result.results.is_empty());
        assert!(!result.depends_on_changed_tests());
        assert_eq!(review::DISPATCHES.get(), before);
        assert!(result.receipt(&access, "pi")?.accept(&access).is_err());
    }
    Ok(())
}

#[test]
#[ignore = "uses the local command runner and its interruptible wait"]
fn cancellation_aborts_a_slow_check_without_dispatching_another_view() -> Test {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("project");
    fs::create_dir_all(project.join("tests"))?;
    fs::write(project.join("tests/cart.sh"), "false\n")?;
    let access = isolated(tmp.path())?;
    for prefix in [false, true] {
        let mut checks = vec![
            check("slow", "sleep 20; echo late > late"),
            check("later", "true"),
        ];
        if prefix {
            checks.insert(0, check("first", "printf retained"));
        }
        let before = review::DISPATCHES.get();
        let slow = before + 1 + usize::from(prefix);
        let started = Cell::new(None);
        let cancel = || {
            if review::DISPATCHES.get() < slow {
                return false;
            }
            let start = started.get().unwrap_or_else(Instant::now);
            started.set(Some(start));
            start.elapsed() >= Duration::from_millis(750)
        };
        let proposal = access
            .evaluate_cancellable(
                &project,
                original(),
                attempt(),
                Usage {
                    requests: 2,
                    total_tokens: Some(321),
                },
                review::Checks {
                    required: &checks,
                    tools: &[],
                    deadline: Instant::now() + Duration::from_secs(45),
                },
                &cancel,
            )?
            .receipt(&access, "dsh")?;
        assert!(
            started.get().ok_or("slow check never launched")?.elapsed() < Duration::from_secs(12)
        );
        assert_eq!(review::DISPATCHES.get(), slow);
        assert_eq!(proposal.attempt().stop, "cancelled");
        assert_eq!(proposal.verdict(), Verdict::NotVerified);
        assert_eq!(proposal.usage.requests, 2);
        assert_eq!(proposal.usage.total_tokens, Some(321));
        assert_eq!(proposal.results.len(), usize::from(prefix));
        if prefix {
            assert_eq!(proposal.results[0].output, "retained");
            assert_eq!(proposal.results[0].verdict, Verdict::Passed);
            assert_eq!(
                proposal.verification_results()[0].verdict,
                Verdict::NotVerified
            );
        }
        assert!(proposal.changed_results.as_ref().is_some_and(Vec::is_empty));
        assert!(!proposal.depends_on_changed_tests());
        let id = proposal.id.clone();
        assert!(proposal.accept(&access).is_err());
        assert!(access.agent_publication(&project, &id)?.is_none());
        assert_eq!(
            fs::read_to_string(project.join("tests/cart.sh"))?,
            "false\n"
        );
        assert!(!project.join("late").try_exists()?);
    }
    Ok(())
}

#[test]
#[ignore = "verifies original and proposed tests, then interrupts the revised recheck"]
fn cancelling_a_revised_specification_check_keeps_the_original_project() -> Test {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("project");
    fs::create_dir_all(project.join("tests"))?;
    fs::write(project.join("tests/cart.sh"), "false\n")?;
    let access = isolated(tmp.path())?;
    let mut changed = attempt();
    changed.changes[0].1 = "sleep 2; true\n".into();
    let checks = [
        check("total", "sh tests/cart.sh"),
        check("still required", "true"),
    ];
    let proposal = access.verify_agent(
        &project,
        original(),
        changed,
        Usage::default(),
        review::Checks {
            required: &checks,
            tools: &[],
            deadline: Instant::now() + Duration::from_secs(45),
        },
    )?;
    assert!(proposal.depends_on_changed_tests());
    let id = proposal.id.clone();
    let before = review::DISPATCHES.get();
    let start = Instant::now();
    assert!(
        proposal
            .accept_changed_cancellable(&access, || {
                review::DISPATCHES.get() > before && start.elapsed() >= Duration::from_millis(250)
            })
            .is_err()
    );
    assert_eq!(review::DISPATCHES.get(), before + 1);
    assert!(access.agent_publication(&project, &id)?.is_none());
    assert_eq!(
        fs::read_to_string(project.join("tests/cart.sh"))?,
        "false\n"
    );
    Ok(())
}

#[test]
#[ignore = "deadline expires in the running local runner"]
fn external_check_deadline_stops_before_the_next_check() -> Test {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("project");
    fs::create_dir(&project)?;
    let access = isolated(tmp.path())?;
    let checks = [check("slow", "sleep 20"), check("next", "true")];
    let before = review::DISPATCHES.get();
    let start = Instant::now();
    let proposal = access.evaluate_cancellable(
        &project,
        original(),
        attempt(),
        Usage::default(),
        review::Checks {
            required: &checks,
            tools: &[],
            deadline: start + Duration::from_millis(850),
        },
        &|| false,
    )?;
    assert_eq!(review::DISPATCHES.get(), before + 1);
    assert!(start.elapsed() < Duration::from_secs(12));
    assert!(proposal.expired());
    assert_eq!(proposal.attempt().stop, "time_limit");
    assert_eq!(proposal.verdict(), Verdict::NotVerified);
    assert!(proposal.results.is_empty());
    Ok(())
}
