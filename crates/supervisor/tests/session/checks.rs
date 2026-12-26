use std::slice::from_ref;

use ievolve_core::{Check, CheckResult, Verdict};
use ievolve_supervisor::{MAX_CHECKS, MAX_COMMAND_BYTES, MAX_REQUIREMENT_BYTES, verdict};

use super::{A, BODY, Session, Store, Test, Vault, code, command, request};

fn check(requirement: &str, command: &str) -> Check {
    Check {
        requirement: requirement.into(),
        command: command.into(),
    }
}

fn result(check: &Check, verdict: Verdict) -> CheckResult {
    CheckResult {
        check: check.clone(),
        started_ms: 1_800_000_000_123,
        duration_ms: 78,
        verdict,
        output: "private check output".into(),
    }
}

#[test]
fn only_complete_consistent_evidence_can_pass_and_any_failure_wins() {
    use Verdict::*;
    let a = check("A", "test a");
    let b = check("B", "test b");
    let required = [a.clone(), b.clone()];
    let ok = result(&a, Passed);
    let other = result(&b, Passed);
    let stale = result(&check("A", "other"), Passed);
    assert_eq!(verdict(&[], &[]), NotVerified);
    assert_eq!(verdict(&required, &[]), NotVerified);
    assert_eq!(verdict(&required, from_ref(&ok)), NotVerified);
    assert_eq!(verdict(&required, &[ok.clone(), ok.clone()]), NotVerified);
    assert_eq!(verdict(&required, &[other.clone(), stale]), NotVerified);
    assert_eq!(
        verdict(&required, &[ok.clone(), result(&b, NotVerified)]),
        NotVerified
    );
    assert_eq!(verdict(&required, &[other.clone(), ok.clone()]), Passed);
    assert_eq!(
        verdict(from_ref(&a), &[other.clone(), ok.clone()]),
        NotVerified
    );
    assert_eq!(
        verdict(&[a.clone(), a.clone()], &[ok.clone(), ok]),
        NotVerified
    );
    assert_eq!(verdict(&required, &[result(&b, Failed)]), Failed);
    assert_eq!(
        verdict(&required, &[result(&a, NotVerified), result(&b, Failed)]),
        Failed
    );
}

#[test]
fn project_and_user_checks_survive_rewind_and_explicit_removals_survive_project_reload() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let root = dir.path();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    let project = check("Build", "cargo build");
    let user = check("Tests", "cargo test");
    session.add_project_checks(from_ref(&project))?;
    session.checkpoint(A)?;
    session.update_checks(&[user.clone(), user.clone()], &[])?;
    session.add_project_checks(&[])?;
    assert_eq!(session.checks(), [project.clone(), user.clone()]);
    session.update_checks(&[], from_ref(&project.requirement))?;
    session.rewind(1)?;
    drop(session);

    let mut session = Session::open(root, &vault, Some(&id))?;
    session.add_project_checks(from_ref(&project))?;
    assert_eq!(session.checks(), from_ref(&user));
    let replacement = check("Build", "cargo build --release");
    session.update_checks(from_ref(&replacement), &[])?;
    drop(session);
    let mut session = Session::open(root, &vault, Some(&id))?;
    session.add_project_checks(from_ref(&project))?;
    assert_eq!(session.checks(), [user, replacement]);
    let mut other = Session::open(root, &vault, None)?;
    other.add_project_checks(from_ref(&project))?;
    assert_eq!(other.checks(), [project]);
    Ok(())
}

#[test]
fn a_single_transaction_can_override_a_changed_project_check_and_remove_a_new_one() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut session = Session::open(dir.path(), &vault, None)?;
    let id = session.id().to_owned();
    let build = check("Build", "cargo build");
    session.add_project_checks(from_ref(&build))?;
    let revised = [
        check("Build", "cargo check"),
        check("Format", "cargo fmt --check"),
    ];
    let user = check("Build", "cargo build --locked");
    let remove = ["Build".into(), "Format".into()];
    session.configure_checks(&revised, from_ref(&user), &remove)?;
    assert_eq!(Store::observe(dir.path(), &vault, &id)?.len(), 2);
    drop(session);
    let mut session = Session::open(dir.path(), &vault, Some(&id))?;
    session.configure_checks(&revised, &[], &[])?;
    assert_eq!(session.checks(), [user]);
    Ok(())
}

#[test]
fn replacements_are_explicit_atomic_and_duplicates_do_not_grow_the_journal() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let root = dir.path();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    let base = check("Build", "cargo build");
    let added = check("Tests", "cargo test");
    let replacement = check("Build", "cargo check");
    session.add_project_checks(from_ref(&base))?;
    session.update_checks(from_ref(&base), &[])?;
    session.add_project_checks(from_ref(&base))?;
    assert!(session.add_project_checks(from_ref(&replacement)).is_err());
    assert_eq!(
        code(session.update_checks(&[added, replacement.clone()], &[])).as_deref(),
        Some("check_conflict")
    );
    assert!(
        session
            .update_checks(from_ref(&replacement), &["build".into()])
            .is_err()
    );
    assert!(
        session
            .update_checks(&[check("Tests", "")], from_ref(&base.requirement))
            .is_err()
    );
    assert_eq!(session.checks(), from_ref(&base));
    assert_eq!(Store::observe(root, &vault, &id)?.len(), 1);
    session.update_checks(from_ref(&replacement), from_ref(&base.requirement))?;
    drop(session);
    let session = Session::open(root, &vault, Some(&id))?;
    assert_eq!(session.checks(), [replacement]);
    Ok(())
}

#[test]
fn invalid_or_excess_checks_cannot_replace_a_valid_set() -> Test {
    let dir = tempfile::tempdir()?;
    let mut session = Session::open(dir.path(), &Vault::default(), None)?;
    for invalid in [
        check("", "test"),
        check("  ", "test"),
        check("build", " "),
        check("build", "run\nother"),
        check("build", "run [REDACTED]"),
        check("bad\x1bname", "test"),
        check(&"é".repeat(MAX_REQUIREMENT_BYTES / 2 + 1), "test"),
        check("build", &"x".repeat(MAX_COMMAND_BYTES + 1)),
    ] {
        assert_eq!(
            code(session.update_checks(&[invalid], &[])).as_deref(),
            Some("invalid_check")
        );
    }
    let mut full = vec![check(
        &"a".repeat(MAX_REQUIREMENT_BYTES),
        &"x".repeat(MAX_COMMAND_BYTES),
    )];
    full.extend((1..MAX_CHECKS).map(|i| check(&format!("check {i}"), "test")));
    session.update_checks(&full, &[])?;
    assert!(
        session
            .add_project_checks(&[check("extra", "test")])
            .is_err()
    );
    assert_eq!(session.checks(), full);
    Ok(())
}

#[test]
fn audit_records_keep_exact_results_without_affecting_model_history_or_pending_intents() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let root = dir.path();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    let required = check("Tests", "cargo test");
    let evidence = result(&required, Verdict::Failed);
    session.sent(&request()?, BODY)?;
    session.completed(&[])?;
    session.add_project_checks(from_ref(&required))?;
    assert!(
        session
            .record_check(&result(&check("Tests", "other"), Verdict::Passed))
            .is_err()
    );
    session.command_started(&command("run", "run_check")?)?;
    assert!(
        session
            .update_checks(&[], from_ref(&required.requirement))
            .is_err()
    );
    session.record_check(&evidence)?;
    drop(session);
    let mut session = Session::open(root, &vault, Some(&id))?;
    assert!(session.history().is_err());
    assert_eq!(
        session.pending_command().map(|c| c.call_id.as_str()),
        Some("run")
    );
    session.command_finished(
        "run",
        &ievolve_core::ToolOutput {
            image: None,
            ok: false,
            output: "failed".into(),
        },
    )?;
    assert_eq!(session.history()?.ok_or("request")?.items, request()?.items);
    assert_eq!(Session::observe(root, &vault, &id)?, [BODY]);
    let records = Store::observe(root, &vault, &id)?;
    let audited: serde_json::Value = serde_json::from_slice(&records[4])?;
    assert_eq!(
        audited["CheckRecorded"]["result"],
        serde_json::to_value(&evidence)?
    );
    let encrypted = std::fs::read(root.join("sessions").join(format!("{id}.log")))?;
    for value in [&evidence.output, &required.command] {
        assert!(
            !encrypted
                .windows(value.len())
                .any(|bytes| bytes == value.as_bytes())
        );
    }
    Ok(())
}
