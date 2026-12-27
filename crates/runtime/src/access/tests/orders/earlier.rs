//! Negative test for the first, incomplete order comparison.
use super::{Test, comparison};
use crate::eval::{Arm, Behavior, Benefit, Class, Missing, Outcome};
use ievolve_core::ModelEvent;
use ievolve_evolve::{schedule::Schedule, verdict::decide};
use ievolve_model::Recording;
use std::path::Path;

#[test]
fn missing_order_result_prevents_verification_and_approval() -> Test {
    use Arm::*;
    let dir =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/order-events/incomplete");
    let mut schedule = Schedule::new(
        &[
            (2, Class::Positive),
            (3, Class::Positive),
            (4, Class::Negative),
            (5, Class::Negative),
        ],
        &[A, B, C, D],
        comparison::BUDGET,
    )?;
    // Project the original verifier observations onto the scheduler's empty slots.
    // Keep the scheduler's empty time and cost fields. This in-memory projection
    // only tests the verdict and is never saved or used to report spending.
    let (mut recordings, mut input, mut output) = (0, 0_u64, 0_u64);
    for (slot, mut row) in schedule.pending().into_iter().zip(schedule.receipts()) {
        let file = dir.join(format!("eval-{}-{:?}.json", slot.task, slot.arm));
        if (slot.task, slot.arm) == (3, D) {
            // Only the aggregate usage and trigger survived for this unavailable run.
            assert!(!file.try_exists()?);
            assert_eq!(row.outcome, Outcome::Missing(Missing::Unavailable));
            row.triggered = true;
            row.input_tokens = 10_786;
            row.output_tokens = 275;
        } else {
            (row.input_tokens, row.output_tokens) = recorded_tokens(&file, slot.task)?;
            recordings += 1;
            input += row.input_tokens;
            output += row.output_tokens;
            row.outcome = match (slot.task, slot.arm) {
                (2, D) => {
                    row.triggered = true;
                    row.checks_run = 2;
                    Outcome::Passed
                }
                (3, B) => {
                    assert_eq!((row.input_tokens, row.output_tokens), (5_437, 145));
                    row.charge_uncertain = true;
                    Outcome::Failed
                }
                (2 | 3, _) => Outcome::Failed,
                (4 | 5, _) => Outcome::Passed,
                _ => return Err("Unexpected holdout in the first comparison".into()),
            };
        }
        schedule.start(slot)?;
        schedule.finish(row)?;
    }
    assert_eq!((recordings, input, output), (15, 125_137, 2_782));
    schedule.validate()?;
    assert!(!schedule.complete());
    assert!(schedule.pending().is_empty());
    let decision = decide(&schedule);
    assert_eq!(decision.behavior, Behavior::InsufficientEvidence);
    assert_eq!(decision.benefit, Benefit::Unproven);
    assert_eq!((decision.wins, decision.losses, decision.ties), (1, 0, 2));
    assert_eq!(decision.p_value, None);
    assert!(comparison::require_verified(&decision).is_err());
    assert!(!dir.join("approval.json").try_exists()?);
    Ok(())
}

fn recorded_tokens(file: &Path, task: i64) -> Test<(u64, u64)> {
    let recording = Recording::load(file)?;
    assert_eq!(recording.model, "gpt-6-luna");
    assert_eq!(recording.effort, "none");
    let path = match task {
        2 => "messages/shipment_sent.py",
        3 => "messages/order_cancelled.py",
        4 => "internal/dispatch.py",
        5 => "internal/stock.py",
        _ => return Err("Unexpected recorded task".into()),
    };
    assert!(
        recording.turns[0]
            .request
            .items
            .iter()
            .any(|item| item.raw.get().contains(path))
    );
    let (mut input, mut output) = (0, 0);
    for turn in recording.turns {
        let Some(ModelEvent::Finished { usage, .. }) = turn.events.last() else {
            return Err("Missing recorded usage".into());
        };
        input += usage.input;
        output += usage.output;
    }
    Ok((input, output))
}
