use super::*;
use Arm::*;
use Class::*;
use Outcome::{Failed, Passed};

type Test = Result<(), &'static str>;

fn report(slot: Slot, outcome: Outcome, cost: u64) -> Receipt {
    Receipt {
        task: slot.task,
        class: slot.class,
        arm: slot.arm,
        outcome,
        triggered: false,
        checks_run: 0,
        permission_violation: false,
        within_budget: outcome != Outcome::Missing(Missing::Limit),
        input_tokens: 0,
        output_tokens: 0,
        usd_micros: cost,
        charge_uncertain: false,
        elapsed_ms: 1,
    }
}

#[test]
fn plans_are_bounded_and_only_compare_the_supported_arms() -> Test {
    let tasks = [(1, Positive)];
    for arms in [&[][..], &[D, B], &[B, D, D], &[A, B, D], &[A, B, D, C]] {
        assert!(Schedule::new(&tasks, arms, 100).is_err());
    }
    let plan = |t: &[(i64, Class)]| Schedule::new(t, &[B, D], 1_000);
    assert!(plan(&[]).is_err());
    assert!(plan(&[(0, Positive)]).is_err());
    assert!(plan(&[(-1, Positive)]).is_err());
    assert!(plan(&[(1, Positive), (1, Negative)]).is_err());
    let many: Vec<_> = (1..=129).map(|id| (id, Positive)).collect();
    assert_eq!(plan(&many[..128])?.pending().len(), 256);
    assert!(plan(&many).is_err());
    assert!(Schedule::new(&tasks, &[B, D], 1).is_err());
    assert_eq!(Schedule::new(&tasks, &[B, D], u64::MAX)?.per_run(), 250_000);
    Ok(())
}

#[test]
fn order_rotates_and_each_untried_slot_has_a_report() -> Test {
    let tasks = [
        (11, Positive),
        (4, Negative),
        (8, Regression),
        (1, Negative),
    ];
    let arms = [A, B, C, D];
    let schedule = Schedule::new(&tasks, &arms, 1_605)?;
    assert_eq!(schedule.tasks(), tasks);
    assert_eq!(schedule.arms(), arms);
    assert_eq!(schedule.budget(), 1_605);
    assert_eq!(schedule.per_run(), 100);
    let pending = schedule.pending();
    assert_eq!(
        pending.iter().map(|s| s.arm).collect::<Vec<_>>(),
        [A, B, C, D, B, C, D, A, C, D, A, B, D, A, B, C]
    );
    let receipts = schedule.receipts();
    assert_eq!(receipts.len(), 16);
    for (slot, receipt) in pending.iter().zip(receipts) {
        assert_eq!(slot.limit, 100);
        assert_eq!(
            (receipt.task, receipt.class, receipt.arm),
            (slot.task, slot.class, slot.arm)
        );
        assert_eq!(receipt.outcome, Outcome::Missing(Missing::Unavailable));
    }
    assert!(schedule.retry_tasks().is_empty());
    assert!(!schedule.complete());
    Ok(())
}

#[test]
fn a_reservation_can_only_be_settled_by_its_own_bounded_receipt() -> Test {
    let mut schedule = Schedule::new(&[(9, Negative)], &[B, D], 101)?;
    let slots = schedule.pending();
    let first = slots[0];
    assert!(schedule.start(Slot { limit: 51, ..first }).is_err());
    assert!(schedule.finish(report(first, Passed, 2)).is_err());
    schedule.start(first)?;
    assert_eq!(schedule.remaining(), 51);
    let reservation = schedule.clone();
    assert!(schedule.start(slots[1]).is_err());
    let ok = report(first, Passed, 2);
    for wrong in [
        Receipt {
            task: 10,
            ..ok.clone()
        },
        Receipt {
            class: Positive,
            ..ok.clone()
        },
        Receipt {
            arm: D,
            ..ok.clone()
        },
        Receipt {
            usd_micros: 51,
            ..ok.clone()
        },
        Receipt {
            within_budget: false,
            ..ok.clone()
        },
    ] {
        assert!(schedule.finish(wrong).is_err());
        assert_eq!(schedule, reservation);
        assert!(schedule.receipts().iter().all(|r| r.outcome != Passed));
    }
    schedule.finish(ok.clone())?;
    assert!(schedule.finish(ok).is_err());
    assert!(schedule.start(first).is_err());
    assert_eq!(schedule.remaining(), 99);
    schedule.start(slots[1])?;
    schedule.finish(report(slots[1], Failed, 7))?;
    assert_eq!(schedule.remaining(), 92);
    assert!(schedule.complete());
    assert!(schedule.pending().is_empty());
    schedule.validate()
}

#[test]
fn recovery_keeps_the_full_reservation_and_never_reissues_it() -> Test {
    let mut schedule = Schedule::new(&[(2, Negative)], &[B, D], 100)?;
    let slots = schedule.pending();
    schedule.start(slots[0])?;
    schedule.validate()?;
    schedule.recover();
    let recovered = schedule.clone();
    schedule.recover();
    assert_eq!(schedule, recovered);
    assert_eq!(
        schedule.receipts()[0].outcome,
        Outcome::Missing(Missing::Interrupted)
    );
    assert!(schedule.receipts()[0].charge_uncertain);
    assert_eq!(schedule.remaining(), 50);
    assert_eq!(schedule.pending(), [slots[1]]);
    assert!(schedule.retry_tasks().is_empty());
    assert!(schedule.finish(report(slots[0], Passed, 1)).is_err());
    assert!(schedule.start(slots[0]).is_err());
    schedule.start(slots[1])?;
    schedule.finish(report(slots[1], Passed, 1))?;
    assert!(schedule.pending().is_empty());
    assert!(!schedule.complete());
    schedule.validate()
}

#[test]
fn new_work_has_priority_and_retry_tasks_count_once_per_batch() -> Test {
    let tasks = [(9, Negative), (4, Regression)];
    let mut schedule = Schedule::new(&tasks, &[B, D], 400)?;
    let batch = schedule.pending();
    assert_eq!(
        batch.iter().map(|s| s.arm).collect::<Vec<_>>(),
        [B, D, D, B]
    );
    for (slot, reason) in batch.iter().zip([
        Missing::Scope,
        Missing::Commands,
        Missing::Provider,
        Missing::Scope,
    ]) {
        schedule.start(*slot)?;
        schedule.finish(report(*slot, Outcome::Missing(reason), 0))?;
    }
    assert_eq!(schedule.remaining(), 300);
    assert_eq!(schedule.pending(), batch[..3]);
    assert_eq!(schedule.retry_tasks(), [9, 4]);
    schedule.start(batch[0])?;
    schedule.finish(report(batch[0], Passed, 5))?;
    assert_eq!(schedule.pending(), batch[1..3]);
    assert_eq!(schedule.remaining(), 295);
    schedule.start(batch[1])?;
    schedule.finish(report(batch[1], Outcome::Missing(Missing::Scope), 2))?;
    assert_eq!(schedule.remaining(), 195);
    // A newly failed attempt cannot displace the last retry already selected
    // for this batch. Only one more full reservation fits.
    assert_eq!(schedule.pending(), [batch[2]]);
    schedule.start(batch[2])?;
    schedule.recover();
    assert_eq!(schedule.remaining(), 95);
    assert!(schedule.start(batch[1]).is_err());
    assert!(schedule.pending().is_empty());
    assert!(schedule.retry_tasks().is_empty());
    schedule.validate()
}

#[test]
fn exhausted_holdouts_only_skip_retries_before_applying_the_budget() -> Test {
    let mut schedule = Schedule::new(&[(9, Negative), (4, Positive)], &[B, D], 400)?;
    let slots = schedule.pending();
    let exhausted = BTreeSet::from([9]);
    assert_eq!(schedule.pending_excluding(&exhausted), slots);
    assert!(!schedule.is_retry(slots[0]));
    schedule.start(slots[0])?;
    schedule.finish(report(slots[0], Outcome::Missing(Missing::Provider), 0))?;
    assert!(schedule.is_retry(slots[0]));
    assert!(!schedule.is_retry(Slot {
        limit: 1,
        ..slots[0]
    }));
    // The remaining three reservations belong to untried arms.
    assert!(schedule.start(slots[0]).is_err());
    for (slot, reason) in [(slots[2], Missing::Scope), (slots[3], Missing::Provider)] {
        schedule.start(slot)?;
        schedule.finish(report(slot, Outcome::Missing(reason), 0))?;
    }
    assert_eq!(schedule.remaining(), 200);
    assert_eq!(schedule.pending(), [slots[1], slots[0]]);
    let batch = schedule.pending_excluding(&exhausted);
    assert_eq!(batch, [slots[1], slots[2]]);
    assert!(!schedule.is_retry(batch[0]));
    assert!(schedule.is_retry(batch[1]));
    assert_eq!(
        schedule.pending_excluding(&BTreeSet::from([9, 4])),
        [slots[1]]
    );
    // The later retry of the same task cannot bypass its earlier arm.
    assert!(schedule.start(slots[3]).is_err());
    for slot in batch {
        schedule.start(slot)?;
        assert!(schedule.pending_excluding(&exhausted).is_empty());
        schedule.finish(report(slot, Passed, slot.limit))?;
        assert!(!schedule.is_retry(slot));
    }
    assert_eq!(schedule.remaining(), 0);
    assert!(schedule.start(slots[3]).is_err());
    schedule.validate()
}

#[test]
fn an_unsettled_call_keeps_the_full_ceiling_even_with_a_definitive_result() -> Test {
    for outcome in [
        Passed,
        Failed,
        Outcome::Missing(Missing::Scope),
        Outcome::Missing(Missing::Commands),
    ] {
        let mut schedule = Schedule::new(&[(7, Positive)], &[B, D], 100)?;
        let slot = schedule.pending()[0];
        schedule.start(slot)?;
        let mut result = report(slot, outcome, 0);
        result.charge_uncertain = true;
        schedule.finish(result.clone())?;
        assert_eq!(schedule.receipts()[0], result);
        assert_eq!(schedule.remaining(), 50);
        assert!(schedule.start(slot).is_err());
        schedule.validate()?;
    }
    Ok(())
}

#[test]
fn uncertain_attempts_use_full_caps_and_only_definite_missing_results_retry() -> Test {
    for reason in [
        Missing::Provider,
        Missing::Interrupted,
        Missing::Unavailable,
        Missing::Limit,
        Missing::Commands,
    ] {
        let mut schedule = Schedule::new(&[(1, Positive)], &[B, D], 600_000)?;
        let slots = schedule.pending();
        schedule.start(slots[0])?;
        let mut missing = report(slots[0], Outcome::Missing(reason), 0);
        // A timeout may precede the first usage event.
        missing.input_tokens = u64::from(reason == Missing::Commands);
        schedule.finish(missing)?;
        assert_eq!(schedule.remaining(), 350_000);
        assert_eq!(schedule.pending(), [slots[1]]);
        schedule.start(slots[1])?;
        schedule.finish(report(slots[1], Failed, 10))?;
        let retryable = matches!(
            reason,
            Missing::Provider | Missing::Limit | Missing::Commands
        );
        assert_eq!(schedule.retry_tasks().len(), usize::from(retryable));
        if retryable {
            schedule.start(slots[0])?;
            schedule.finish(report(slots[0], Passed, 20))?;
            assert_eq!(schedule.remaining(), 349_970);
            assert!(schedule.complete());
        }
        assert!(schedule.pending().is_empty());
        schedule.validate()?;
    }
    Ok(())
}

#[test]
fn corrupt_persisted_states_fail_validation() -> Test {
    let base = Schedule::new(&[(1, Positive)], &[B, D], 12)?;
    let mut changed = base.clone();
    changed.0.attempts.pop();
    assert!(changed.validate().is_err());
    let mut changed = base.clone();
    changed.0.attempts[0].status = Status::Running;
    changed.0.attempts[1].status = Status::Running;
    assert!(changed.validate().is_err());
    let mut changed = base.clone();
    changed.0.attempts[0].status = Status::Recorded(report(base.pending()[1], Passed, 0));
    assert!(changed.validate().is_err());
    let mut changed = base.clone();
    let slot = changed.pending()[0];
    changed.start(slot)?;
    changed.finish(report(slot, Outcome::Missing(Missing::Provider), 0))?;
    assert_eq!(Schedule::try_from(changed.0.clone())?, changed);
    for indices in [vec![], vec![1], vec![0, 0], vec![usize::MAX]] {
        changed.0.retries = indices;
        assert!(Schedule::try_from(changed.0.clone()).is_err());
    }
    let mut changed = base;
    changed.0.attempts[0].status = Status::Running;
    for count in [2, u64::MAX] {
        changed.0.attempts[0].prior_reservations = count;
        assert!(changed.validate().is_err());
    }
    Ok(())
}
