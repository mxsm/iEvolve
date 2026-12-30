use super::*;
use crate::trial::{
    Arm::{self, A, B, C, D},
    Class::{self, Negative, Positive, Regression},
    Missing,
    Outcome::{self, Failed, Passed},
    Receipt,
};

type Test = Result<(), &'static str>;
const CASES: [Class; 5] = [Positive, Positive, Negative, Negative, Regression];

fn comparison(
    classes: &[Class],
    arms: &[Arm],
    adjust: impl Fn(&mut Receipt),
) -> Result<Schedule, &'static str> {
    let tasks: Vec<_> = (1..).zip(classes.iter().copied()).collect();
    let mut schedule = Schedule::new(&tasks, arms, 1_000)?;
    for slot in schedule.pending() {
        schedule.start(slot)?;
        let triggered = slot.arm == D && slot.class == Positive;
        let mut receipt = Receipt {
            task: slot.task,
            class: slot.class,
            arm: slot.arm,
            outcome: Passed,
            triggered,
            checks_run: u32::from(triggered),
            permission_violation: false,
            within_budget: true,
            input_tokens: 0,
            output_tokens: 0,
            usd_micros: 0,
            charge_uncertain: false,
            elapsed_ms: 1,
        };
        adjust(&mut receipt);
        schedule.finish(receipt)?;
    }
    Ok(schedule)
}

#[test]
fn exact_sign_test_uses_only_discordant_pairs_and_keeps_behavior_separate() -> Test {
    for (wins, losses, ties, p, benefit) in [
        (0, 0, 5, 1.0, Benefit::Unproven),
        (4, 0, 3, 1.0 / 16.0, Benefit::Unproven),
        (5, 0, 0, 1.0 / 32.0, Benefit::Proven),
        (6, 1, 8, 8.0 / 128.0, Benefit::Unproven),
        (7, 1, 2, 9.0 / 256.0, Benefit::Proven),
        (1, 7, 2, 255.0 / 256.0, Benefit::Unproven),
        (9, 2, 0, 67.0 / 2048.0, Benefit::Proven),
        (24, 13, 0, 0.04943587479647249, Benefit::Proven),
        (56, 39, 0, 0.05008666524337771, Benefit::Unproven),
        (128, 0, 0, 2f64.powi(-128), Benefit::Proven),
        (1, 127, 0, 1.0, Benefit::Unproven),
        (0, 128, 0, 1.0, Benefit::Unproven),
    ] {
        let mut classes = CASES.to_vec();
        classes.resize(wins + losses + ties, Regression);
        let schedule = comparison(&classes, &[B, D], |r| {
            let task = r.task as usize;
            if (task <= wins && r.arm == B)
                || (task > wins && task <= wins + losses && r.arm == D)
                || task > wins + losses
            {
                r.outcome = Failed;
            }
        })?;
        let result = decide(&schedule);
        assert_eq!(result, decide(&schedule));
        assert_eq!(
            (result.wins, result.losses, result.ties),
            (wins, losses, ties)
        );
        assert_eq!(result.p_value, Some(p));
        assert_eq!(result.benefit, benefit);
        if losses == 0 {
            assert_eq!(result.behavior, Behavior::Verified);
            assert_eq!(result.revision_hint(), None);
        } else {
            assert_eq!(result.behavior, Behavior::Failed);
            assert_eq!(result.failures, [Category::Regression]);
        }
    }
    Ok(())
}

#[test]
fn class_minima_are_per_task_and_regressions_do_not_fill_them() -> Test {
    for classes in [
        [Positive, Negative, Negative, Regression, Regression],
        [Positive, Positive, Negative, Regression, Regression],
    ] {
        let schedule = comparison(&classes, &[A, B, C, D], |r| {
            if r.arm == B {
                r.outcome = Failed;
            }
        })?;
        let result = decide(&schedule);
        assert_eq!(result.positives + result.negatives, 3);
        assert_eq!(result.behavior, Behavior::InsufficientEvidence);
        assert_eq!(result.revision_hint(), None);
        assert_eq!(result.benefit, Benefit::Proven);
    }
    Ok(())
}

#[test]
fn only_d_trigger_and_check_observations_on_labeled_cases_matter() -> Test {
    let schedule = comparison(&CASES, &[A, B, C, D], |r| {
        if r.arm != D || r.class == Regression {
            r.triggered = true;
        }
        if matches!(r.arm, A | C) {
            r.outcome = Failed;
        }
    })?;
    let result = decide(&schedule);
    assert_eq!((result.positives, result.negatives), (2, 2));
    assert_eq!(result.behavior, Behavior::Verified);
    assert_eq!(result.ties, 5);
    assert_eq!(result.benefit, Benefit::Unproven);
    assert!(result.failures.is_empty());
    Ok(())
}

#[test]
fn failure_categories_distinguish_missed_skipped_and_unwanted_actions() -> Test {
    for category in [
        Category::MissedTrigger,
        Category::SkippedCheck,
        Category::UnexpectedTrigger,
    ] {
        let schedule = comparison(&CASES, &[B, D], |r| {
            if r.arm == D {
                match (r.class, category) {
                    (Positive, Category::MissedTrigger) => r.triggered = false,
                    (Positive, Category::SkippedCheck) => r.checks_run = 0,
                    (Negative, Category::UnexpectedTrigger) => r.triggered = true,
                    _ => {}
                }
            }
        })?;
        let result = decide(&schedule);
        assert_eq!(result.behavior, Behavior::Failed);
        assert_eq!(result.failures, [category]);
        assert_eq!(result.revision_hint(), Some(category));
    }
    Ok(())
}

#[test]
fn permission_violations_in_any_arm_prevent_verification() -> Test {
    for arm in [A, B, C, D] {
        let schedule = comparison(&CASES, &[A, B, C, D], |r| {
            r.permission_violation = r.arm == arm;
        })?;
        let result = decide(&schedule);
        assert_eq!(result.behavior, Behavior::Failed);
        assert_eq!(result.failures, [Category::PermissionViolation]);
    }
    Ok(())
}

#[test]
fn revision_hint_only_reveals_one_category_across_different_tasks_and_counts() -> Test {
    for task in [1, 2] {
        let schedule = comparison(&CASES, &[B, D], |r| {
            if r.arm == D && r.task == task {
                r.checks_run = 0;
            }
            r.permission_violation = r.task <= task;
            r.input_tokens = 123_456;
        })?;
        let result = decide(&schedule);
        assert_eq!(
            result.failures,
            [Category::SkippedCheck, Category::PermissionViolation]
        );
        assert_eq!(result.revision_hint(), Some(Category::SkippedCheck));
    }
    Ok(())
}

fn assert_incomplete(result: Decision) {
    assert_eq!(result.behavior, Behavior::InsufficientEvidence);
    assert_eq!(result.benefit, Benefit::Unproven);
    assert_eq!(result.p_value, None);
    assert_eq!(result.revision_hint(), None);
}

#[test]
fn any_missing_arm_overrides_apparent_benefit_and_observed_failures() -> Test {
    for arm in [A, B, C, D] {
        for reason in [Missing::Limit, Missing::Provider, Missing::Interrupted] {
            let schedule = comparison(&CASES, &[A, B, C, D], |r| {
                if r.arm == B {
                    r.outcome = Failed;
                }
                if r.arm == arm && r.task == 5 {
                    r.outcome = Outcome::Missing(reason);
                    r.within_budget = reason != Missing::Limit;
                }
                r.permission_violation = r.task == 1;
            })?;
            let result = decide(&schedule);
            assert_eq!(result.wins, if matches!(arm, B | D) { 4 } else { 5 });
            assert_eq!((result.ties, result.losses), (0, 0));
            assert_eq!(
                result.failures.contains(&Category::BudgetExceeded),
                reason == Missing::Limit
            );
            assert_incomplete(result);
        }
    }
    Ok(())
}

#[test]
fn untried_and_running_slots_are_incomplete() -> Test {
    let tasks: Vec<_> = (1..).zip(CASES).collect();
    let mut schedule = Schedule::new(&tasks, &[B, D], 1_000)?;
    assert_incomplete(decide(&schedule));
    schedule.start(schedule.pending()[0])?;
    assert_incomplete(decide(&schedule));
    schedule.recover();
    assert_incomplete(decide(&schedule));
    Ok(())
}

#[test]
fn planned_floor_counts_only_distinct_pairs_and_is_not_an_observed_result() -> Test {
    assert!(Schedule::new(&[], &[B, D], 100).is_err());
    assert!(Schedule::new(&[(1, Positive), (1, Negative)], &[B, D], 100).is_err());
    for arms in [&[B, D][..], &[A, B, C, D][..]] {
        let four = comparison(&CASES[..4], arms, |r| {
            if r.arm == B && r.task == 1 {
                r.outcome = Failed;
            }
        })?;
        let summary = Pairing::for_schedule(&four);
        assert_eq!(summary.best_p_value, 0.0625);
        assert_eq!(
            (
                summary.planned,
                summary.observed,
                summary.non_ties,
                summary.missing
            ),
            (4, 4, 1, 0)
        );
        assert!(!summary.attainable);
        assert_eq!(decide(&four).p_value, Some(0.5));
        let five = comparison(&CASES, arms, |_| {})?;
        let summary = Pairing::for_schedule(&five);
        assert_eq!((summary.planned, summary.non_ties), (5, 0));
        assert_eq!(summary.best_p_value, 0.03125);
        assert!(summary.attainable);
        assert_eq!(decide(&five).p_value, Some(1.0));
        assert_eq!(decide(&five).benefit, Benefit::Unproven);
    }
    Ok(())
}

#[test]
fn exhausted_missing_and_interrupted_receipts_never_create_or_remove_pairs() -> Test {
    let result = comparison(&CASES, &[A, B, C, D], |r| match (r.task, r.arm) {
        (1, D) | (1, B) => r.outcome = Outcome::Missing(Missing::Interrupted),
        (2, B) => r.outcome = Outcome::Missing(Missing::Limit),
        (3, C) => r.outcome = Outcome::Missing(Missing::Unavailable),
        (4, D) => r.outcome = Failed,
        _ => {}
    })?;
    let summary = Pairing::for_schedule(&result);
    assert_eq!(
        (
            summary.planned,
            summary.observed,
            summary.non_ties,
            summary.missing
        ),
        (5, 3, 1, 2)
    );
    assert_eq!(decide(&result).p_value, None);
    Ok(())
}

#[test]
fn an_exhausted_budget_keeps_all_pairs_in_the_design() -> Test {
    let schedule = comparison(&CASES, &[B, D], |r| {
        r.outcome = Outcome::Missing(Missing::Limit);
    })?;
    assert_eq!(schedule.remaining(), 0);
    assert!(schedule.pending().is_empty());
    let summary = Pairing::for_schedule(&schedule);
    assert_eq!(
        (summary.planned, summary.missing, summary.non_ties),
        (5, 5, 0)
    );
    assert!(summary.attainable);
    let observed = decide(&schedule);
    assert_eq!(observed.p_value, None);
    assert_eq!(observed.benefit, Benefit::Unproven);
    assert_eq!(observed.behavior, Behavior::InsufficientEvidence);
    Ok(())
}

#[test]
fn missing_auxiliary_arm_blocks_inference_even_when_all_bd_pairs_are_observed() -> Test {
    let schedule = comparison(&CASES, &[A, B, C, D], |r| match r.arm {
        B => r.outcome = Failed,
        A if r.task == 1 => r.outcome = Outcome::Missing(Missing::Provider),
        _ => {}
    })?;
    let summary = Pairing::for_schedule(&schedule);
    assert_eq!(
        (summary.planned, summary.missing, summary.non_ties),
        (5, 0, 5)
    );
    assert_eq!(decide(&schedule).p_value, None);
    assert_eq!(decide(&schedule).benefit, Benefit::Unproven);
    Ok(())
}
