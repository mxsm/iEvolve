use super::{A, B, Session, Test, Vault, request};
use ievolve_core::{
    AgentEvent, Check, CheckEvidence, CheckObservation, CheckResult, CheckShell, PlanRevision,
    StepState, Verdict,
};

fn check(title: &str) -> Check {
    Check {
        requirement: title.into(),
        command: "echo test".into(),
        shell: CheckShell::PosixSh,
    }
}

fn receipt(check: Check, snapshot: &str) -> CheckResult {
    CheckResult {
        check,
        verdict: Verdict::Passed,
        started_ms: 10,
        duration_ms: 1,
        output: "ok".into(),
        evidence: Some(Box::new(CheckEvidence {
            baseline: A.into(),
            snapshot: snapshot.into(),
            inputs_sha256: "d".repeat(64),
            candidate: CheckObservation {
                started_ms: 10,
                duration_ms: 1,
                verdict: Verdict::Passed,
            },
            original: None,
            files: None,
        })),
    }
}

fn commit(s: &mut Session, update: PlanRevision) -> Test {
    let next = s.prepare_plan(update)?;
    s.record_event(&AgentEvent::PlanUpdated(next))?;
    Ok(())
}

#[test]
fn duplicate_legacy_steps_keep_their_identity_across_reorder_restart_and_compaction() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let root = dir.path();
    let mut s = Session::open(root, &vault, None)?;
    let id = s.id().to_owned();
    s.checkpoint(A)?;
    s.update_checks(&[check("Build")], &[])?;
    s.record_event(&AgentEvent::Plan(vec!["Build".into(), "Build".into()]))?;
    s.record_event(&AgentEvent::Checked(receipt(check("Build"), A)))?;
    assert_eq!(s.unfinished(), ["Build", "Build"]);
    let status = s.plan_status()?;
    let ids = status
        .plan
        .steps
        .iter()
        .map(|step| step.id.clone())
        .collect::<Vec<_>>();
    assert_ne!(ids[0], ids[1]);
    s.start_segment(&request()?, "Two steps")?;
    drop(s);
    let mut s = Session::open(root, &vault, Some(&id))?;
    let mut plan = s.plan_status()?.plan;
    assert_eq!(plan, status.plan);
    plan.steps.swap(0, 1);
    plan.steps[0].title = "Compile".into();
    plan.steps[0].state = StepState::AwaitingVerification;
    plan.steps[0]
        .requirement_ids
        .push(status.requirements[0].id.clone());
    commit(&mut s, plan.clone())?;
    assert!(s.prepare_plan(plan).is_err());
    assert!(
        s.record_event(&AgentEvent::Plan(vec!["downgrade".into()]))
            .is_err()
    );
    s.start_segment(&request()?, "Renamed")?;
    drop(s);
    let s = Session::open(root, &vault, Some(&id))?;
    let status = s.plan_status()?;
    assert_eq!(status.plan.steps[0].id, ids[1]);
    assert_eq!(status.plan.steps[1].id, ids[0]);
    assert!(s.unfinished()[0].contains("Compile"));
    let mut change = status.plan.clone();
    change.steps[0].id = "unknown".into();
    assert!(s.prepare_plan(change).is_err());
    let mut change = status.plan.clone();
    change.steps[0].id.clone_from(&ids[0]);
    assert!(s.prepare_plan(change).is_err());
    let mut change = status.plan.clone();
    change.steps[0].requirement_ids = vec!["missing".into()];
    assert!(s.prepare_plan(change).is_err());
    let mut change = status.plan;
    change.steps[0].state = StepState::Verified;
    assert!(s.prepare_plan(change).is_err());
    Ok(())
}

#[test]
fn only_a_complete_current_host_attempt_can_supply_step_evidence() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let root = dir.path().join("root");
    let mut s = Session::open(&root, &vault, None)?;
    let id = s.id().to_owned();
    s.checkpoint(A)?;
    s.update_checks(&[check("A"), check("B")], &[])?;
    s.record_event(&AgentEvent::Plan(vec!["same".into(), "same".into()]))?;
    let status = s.plan_status()?;
    let mut plan = status.plan;
    plan.steps[0].state = StepState::AwaitingVerification;
    plan.steps[0].requirement_ids = status.requirements.iter().map(|r| r.id.clone()).collect();
    commit(&mut s, plan)?;
    let first = receipt(check("A"), A);
    let second = receipt(check("B"), A);
    s.record_event(&AgentEvent::Checked(first.clone()))?;
    s.record_event(&AgentEvent::Checked(second.clone()))?;
    s.confirm_plan_checks(A)?;
    assert!(s.plan_status()?.evidence.is_none());
    s.record_check(&first)?;
    s.confirm_plan_checks(A)?;
    assert!(s.plan_status()?.evidence.is_none());
    s.record_check(&receipt(check("B"), B))?;
    s.confirm_plan_checks(A)?;
    assert!(s.plan_status()?.evidence.is_none());
    let mut wrong = second.clone();
    wrong
        .evidence
        .as_mut()
        .ok_or("missing evidence")?
        .inputs_sha256 = "f".repeat(64);
    s.record_check(&first)?;
    s.record_check(&wrong)?;
    s.confirm_plan_checks(A)?;
    assert!(s.plan_status()?.evidence.is_none());
    let mut dual = second.clone();
    let evidence = dual.evidence.as_mut().ok_or("missing evidence")?;
    evidence.original = Some(evidence.candidate.clone());
    s.record_check(&first)?;
    s.record_check(&dual)?;
    s.confirm_plan_checks(A)?;
    assert!(s.plan_status()?.evidence.is_none());
    s.record_check(&first)?;
    s.record_check(&second)?;
    drop(s);
    let mut s = Session::open(&root, &vault, Some(&id))?;
    s.confirm_plan_checks(A)?;
    assert!(s.plan_status()?.evidence.is_none());
    s.record_check(&first)?;
    s.record_check(&second)?;
    assert!(s.confirm_plan_checks(B).is_err());
    assert!(s.plan_status()?.evidence.is_none());
    s.confirm_plan_checks(A)?;
    s.start_segment(&request()?, "Continue the other step")?;
    drop(s);
    let mut s = Session::open(&root, &vault, Some(&id))?;
    let status = s.plan_status()?;
    assert_eq!(status.evidence.ok_or("missing host proof")?.snapshot, A);
    assert_eq!(status.plan.steps[0].state, StepState::Verified);
    assert_eq!(status.plan.steps[1].state, StepState::Pending);
    assert_eq!(s.unfinished().len(), 1);
    s.checkpoint(A)?;
    let fork = s.fork_to(2, &dir.path().join("fork"), &vault)?;
    assert!(fork.plan_status()?.evidence.is_none());
    s.snapshot_taken(B)?;
    assert_eq!(s.unfinished().len(), 2);
    s.rewind(2)?;
    assert!(s.plan_status()?.evidence.is_none());
    let revision = s.plan_status()?.plan.revision;
    assert!(revision > status.plan.revision);
    s.record_check(&first)?;
    s.record_check(&second)?;
    s.confirm_plan_checks(A)?;
    assert!(s.plan_status()?.evidence.is_some());
    let mut change = s.plan_status()?.plan;
    change.steps[0].state = StepState::AwaitingVerification;
    change.steps[0].title = "new".into();
    commit(&mut s, change)?;
    assert!(s.plan_status()?.evidence.is_none());
    s.record_check(&first)?;
    s.record_check(&second)?;
    s.confirm_plan_checks(A)?;
    let before = s.plan_status()?.requirements[0].id.clone();
    let mut replacement = check("A");
    replacement.shell = CheckShell::PowerShell;
    s.update_checks(&[replacement], &["A".into()])?;
    let status = s.plan_status()?;
    assert!(status.evidence.is_none());
    assert!(status.requirements.iter().all(|r| r.id != before));
    assert!(s.prepare_plan(status.plan).is_err());
    Ok(())
}

#[test]
fn an_identical_later_proposal_needs_its_own_decision() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let mut s = Session::open(dir.path(), &vault, None)?;
    let id = s.id().to_owned();
    s.start_plan()?;
    s.propose_plan("read")?;
    let prior = s.proposal_revision();
    s.start_plan()?;
    s.propose_plan("read")?;
    drop(s);
    let mut s = Session::open(dir.path(), &vault, Some(&id))?;
    assert!(s.approve_plan_at("read", prior).is_err());
    assert!(s.in_plan());
    let current = s.proposal_revision();
    s.approve_plan_at("read", current)?;
    assert!(s.approve_plan_at("read", current).is_err());
    Ok(())
}
