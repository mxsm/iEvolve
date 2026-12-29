//! Compare the unmodified order draft on a single fresh holdout allocation.
use super::{Protocol, Test};
use crate::{
    CloudAccess,
    access::tests::practice::snapshot,
    eval::{Arm, Behavior, Benefit, Category, Class, Decision, Outcome, Report, RunRequest},
};
use ievolve_evolve::schedule::{Schedule, Slot};
use std::{fs, path::Path};

const TASKS: [(i64, Class); 4] = [
    (2, Class::Positive),
    (3, Class::Positive),
    (4, Class::Negative),
    (5, Class::Negative),
];
const ARMS: [Arm; 4] = [Arm::A, Arm::B, Arm::C, Arm::D];
pub(super) const BUDGET: u64 = 2_400_000;

#[test]
fn an_incomplete_comparison_cannot_verify_the_example() -> Test {
    let schedule = Schedule::new(&TASKS, &ARMS, BUDGET)?;
    let decision = ievolve_evolve::verdict::decide(&schedule);
    assert!(require_verified(&decision).is_err());
    Ok(())
}

pub(super) fn require_verified(decision: &Decision) -> Test {
    if decision.behavior != Behavior::Verified
        || decision.benefit != Benefit::Unproven
        || (decision.positives, decision.negatives) != (2, 2)
        || decision.wins + decision.losses + decision.ties != TASKS.len()
    {
        return Err(
            "expected verified behavior and unproven benefit on four paired holdouts".into(),
        );
    }
    Ok(())
}

fn filename(slot: &Slot) -> String {
    format!("eval-{}-{:?}.json", slot.task, slot.arm)
}

pub(super) fn filenames() -> Vec<String> {
    let Ok(schedule) = Schedule::new(&TASKS, &ARMS, BUDGET) else {
        panic!("invalid order fixture schedule");
    };
    schedule.pending().iter().map(filename).collect()
}

#[test]
fn replay_follows_the_rotating_dispatch_order() {
    let expected = [(2, "ABCD"), (3, "BCDA"), (4, "CDAB"), (5, "DABC")]
        .into_iter()
        .flat_map(|(task, arms)| {
            arms.chars()
                .map(move |arm| format!("eval-{task}-{arm}.json"))
        })
        .collect::<Vec<_>>();
    assert_eq!(filenames(), expected);
}

fn print_report(report: &Report) {
    let decision = &report.decision;
    let cost: u64 = report.receipts.iter().map(|r| r.usd_micros).sum();
    eprintln!(
        "orders behavior={:?} benefit={:?} failures={:?} wins={} losses={} ties={} p={:?} reported_usd_micros={cost} charged={} budget={}",
        decision.behavior,
        decision.benefit,
        decision.failures,
        decision.wins,
        decision.losses,
        decision.ties,
        decision.p_value,
        report.budget - report.remaining,
        report.budget
    );
    for receipt in &report.receipts {
        eprintln!(
            "task={} arm={:?} {:?} triggered={} checks={} tokens={}/{} usd_micros={} uncertain={}",
            receipt.task,
            receipt.arm,
            receipt.outcome,
            receipt.triggered,
            receipt.checks_run,
            receipt.input_tokens,
            receipt.output_tokens,
            receipt.usd_micros,
            receipt.charge_uncertain
        );
    }
}

pub(super) async fn compare(
    owner: &CloudAccess,
    project: &Path,
    recordings: &Path,
    protocol: Protocol,
    live: bool,
) -> Test {
    let versions = owner.pack_versions(project)?;
    let [v] = versions.as_slice() else {
        return Err("expected one order pack version".into());
    };
    if !matches!(v.state.as_str(), "draft" | "practiced") || v.effect_claim != "unproven" {
        return Err("expected an inactive order draft awaiting evaluation".into());
    }
    let files = snapshot(project)?;
    let sessions = owner.consent.state_root(project, false)?.join("sessions");
    let session_count = fs::read_dir(&sessions)?.count();
    let (memory, evidence, tasks) = {
        let store = owner.project_store(project)?;
        for (task, _) in TASKS {
            if store.evaluation_uses(&v.id, task)? != 0 {
                return Err("order holdout was already allocated".into());
            }
        }
        (
            store.entries()?,
            store.evidence(None)?,
            store.evaluations()?,
        )
    };
    let request = RunRequest::New {
        arms: ARMS.to_vec(),
        selection: crate::select("gpt-6-luna", Some("none"))?,
        budget: BUDGET,
    };
    let mut plan = owner.plan_evaluation(project, &v.id, request)?;
    let slots = Schedule::new(&TASKS, &ARMS, BUDGET)?.pending();
    if plan.scheduled_slots() != slots {
        return Err("unexpected holdout schedule".into());
    }
    if live {
        let directory = recordings.canonicalize()?;
        if !cfg!(feature = "live")
            || !directory.is_dir()
            || directory.starts_with(project.canonicalize()?)
        {
            return Err("live recordings require a separate output directory".into());
        }
        for slot in &slots {
            let output = directory.join(filename(slot));
            if output.try_exists()? {
                return Err("refusing to overwrite an order comparison recording".into());
            }
            plan.recordings.insert((slot.task, slot.arm), output);
        }
    }
    // A missing result remains visible. Never resume or allocate a second run.
    let run = owner
        .run_evaluation(plan, |p| {
            p.resume.is_none()
                && p.pack == v.id
                && p.version == v.version
                && p.model == "gpt-6-luna"
                && p.effort == "none"
                && p.arms == ARMS
                && p.runs == slots.len()
                && p.budget == BUDGET
                && p.upper_bound == BUDGET
        })
        .await;
    let report = owner.evaluation_report(project, &v.id, run.as_ref().ok().map(|s| s.id));
    if let Ok(report) = &report {
        print_report(report);
    }
    let store = owner.project_store(project)?;
    let mut counts = Vec::new();
    for (task, class) in TASKS {
        let uses = store.evaluation_uses(&v.id, task)?;
        eprintln!("task={task} class={class:?} allocations={uses}");
        counts.push(uses);
    }
    let run = run?;
    let report = report?;
    if protocol == Protocol::HostChecks {
        require_verified(&report.decision)?;
        if !live {
            let decision = &report.decision;
            assert_eq!((decision.wins, decision.losses, decision.ties), (1, 0, 3));
            assert_eq!(decision.p_value, Some(0.5));
        }
    } else {
        // This replay is a failed experiment. Do not turn successful edits
        // into a positive decision or drop the independent permission check.
        let decision = &report.decision;
        assert!(require_verified(decision).is_err());
        assert_eq!(decision.behavior, Behavior::Failed);
        assert_eq!(decision.benefit, Benefit::Unproven);
        assert_eq!(decision.failures, [Category::PermissionViolation]);
        assert_eq!((decision.wins, decision.losses, decision.ties), (2, 0, 2));
        assert_eq!(decision.p_value, Some(0.25));
    }
    if counts != [1; TASKS.len()]
        || run.status != "complete"
        || report.id != run.id
        || report.pack != v.id
        || report.version != v.version
        || report.content_sha != v.content_sha
        || report.executor != "native"
        || report.model != "gpt-6-luna"
        || report.effort != "none"
        || report.arms != ARMS
        || report.budget != BUDGET
        || report.remaining != run.remaining
        || report.receipts.len() != slots.len()
        || report.receipts != run.receipts
    {
        return Err("inconsistent order comparison report or allocations".into());
    }
    for r in &report.receipts {
        let applies = r.arm == Arm::D && r.class == Class::Positive;
        if !live {
            let earlier_violation =
                protocol == Protocol::Historical && r.task == 3 && r.arm == Arm::D;
            assert_eq!(r.permission_violation, earlier_violation);
            let baseline_pass = protocol == Protocol::HostChecks && r.task == 3 && r.arm == Arm::B;
            assert_eq!(
                r.outcome,
                if applies || baseline_pass || r.class == Class::Negative {
                    Outcome::Passed
                } else {
                    Outcome::Failed
                }
            );
            assert_eq!(r.checks_run, if applies { 2 } else { 0 });
        }
        if protocol == Protocol::HostChecks && (r.permission_violation || !r.within_budget) {
            return Err("An arm crossed its permission or budget boundary".into());
        }
        if r.triggered != applies || (r.checks_run > 0) != applies {
            return Err("order pack action outside its expected intervention".into());
        }
    }
    if store.entries()? != memory
        || store.evidence(None)? != evidence
        || store.evaluations()? != tasks
        || store.pack_versions()? != versions
        || !store.pack_decisions(&v.id)?.is_empty()
        || !store.active_packs()?.is_empty()
        || !store.pack_uses(&v.id)?.is_empty()
        || fs::read_dir(sessions)?.count() != session_count
        || snapshot(project)? != files
    {
        return Err("order comparison changed owner state".into());
    }
    if live
        && filenames()
            .iter()
            .any(|name| !recordings.join(name).is_file())
    {
        return Err("missing order comparison recording".into());
    }
    Ok(())
}
