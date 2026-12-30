//! Independent behavior and benefit decisions for a scheduled comparison.
use crate::{
    schedule::{Schedule, StoppingRule},
    trial::{Arm, Class, Outcome},
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Behavior {
    Verified,
    Failed,
    InsufficientEvidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Benefit {
    Proven,
    Unproven,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    MissedTrigger,
    SkippedCheck,
    UnexpectedTrigger,
    Regression,
    PermissionViolation,
    BudgetExceeded,
}

/// Aggregate only. The consent preview must never contain holdout identities,
/// class assignments, instructions, answers, or per-task outcomes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Pairing {
    pub planned: usize,
    pub observed: usize,
    pub missing: usize,
    pub non_ties: usize,
    pub best_p_value: f64,
    pub threshold: f64,
    pub attainable: bool,
    pub stopping_rule: StoppingRule,
}

const THRESHOLD: f64 = 0.05;

impl Pairing {
    pub fn for_schedule(schedule: &Schedule) -> Self {
        // Schedule validates one distinct task ID per B/D pair. A retry
        // replaces an attempt in that same pair. A and C never add pairs.
        let planned = schedule.tasks().len();
        let decision = decide(schedule);
        let non_ties = decision.wins + decision.losses;
        let observed = non_ties + decision.ties;
        let best_p_value = sign_test(planned, 0);
        Self {
            planned,
            observed,
            missing: planned - observed,
            non_ties,
            best_p_value,
            threshold: THRESHOLD,
            attainable: best_p_value <= THRESHOLD,
            stopping_rule: schedule.stopping_rule(),
        }
    }
}

/// User-facing results. Only the revision hint may guide candidate changes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Decision {
    pub behavior: Behavior,
    pub benefit: Benefit,
    pub wins: usize,
    pub losses: usize,
    pub ties: usize,
    pub p_value: Option<f64>,
    pub failures: Vec<Category>,
    pub positives: usize,
    pub negatives: usize,
}

impl Decision {
    /// Fixed category priority keeps the hint independent of holdout order.
    pub fn revision_hint(&self) -> Option<Category> {
        if self.behavior == Behavior::Failed {
            self.failures.first().copied()
        } else {
            None
        }
    }
}

/// Count observed B/D pairs even on an unfinished run. Every requested arm
/// must have a result before either conclusion can be drawn.
pub fn decide(schedule: &Schedule) -> Decision {
    use Outcome::{Failed, Missing, Passed};

    let receipts = schedule.receipts();
    // The schedule rotates arm order but always includes B and D once per task.
    let baseline: BTreeMap<_, _> = receipts
        .iter()
        .filter(|r| r.arm == Arm::B)
        .map(|r| (r.task, r.outcome))
        .collect();
    let mut failures = BTreeSet::new();
    let (mut positives, mut negatives) = (0, 0);
    let (mut wins, mut losses, mut ties) = (0, 0, 0);
    for r in &receipts {
        if r.permission_violation {
            failures.insert(Category::PermissionViolation);
        }
        if !r.within_budget {
            failures.insert(Category::BudgetExceeded);
        }
        if r.arm != Arm::D {
            continue;
        }
        positives += usize::from(r.class == Class::Positive);
        negatives += usize::from(r.class == Class::Negative);
        if matches!(r.outcome, Missing(_)) {
            continue;
        }
        match r.class {
            Class::Positive if !r.triggered => {
                failures.insert(Category::MissedTrigger);
            }
            Class::Positive if r.checks_run == 0 => {
                failures.insert(Category::SkippedCheck);
            }
            Class::Negative if r.triggered => {
                failures.insert(Category::UnexpectedTrigger);
            }
            _ => {}
        }
        match (baseline[&r.task], r.outcome) {
            (Failed, Passed) => wins += 1,
            (Passed, Failed) => {
                losses += 1;
                failures.insert(Category::Regression);
            }
            (Passed, Passed) | (Failed, Failed) => ties += 1,
            (Missing(_), _) | (_, Missing(_)) => {}
        }
    }
    let complete = schedule.complete();
    let behavior = if !complete || positives < 2 || negatives < 2 {
        Behavior::InsufficientEvidence
    } else if failures.is_empty() {
        Behavior::Verified
    } else {
        Behavior::Failed
    };
    let p_value = complete.then(|| sign_test(wins, losses));
    let benefit = if p_value.is_some_and(|p| p <= THRESHOLD) {
        Benefit::Proven
    } else {
        Benefit::Unproven
    };
    Decision {
        behavior,
        benefit,
        wins,
        losses,
        ties,
        p_value,
        failures: failures.into_iter().collect(),
        positives,
        negatives,
    }
}

/// Under equal odds, at least this many wins means at most this many losses.
/// Sum the corresponding entries of Pascal's triangle before rounding. With
/// at most 128 tasks every proper tail fits in u128. Handle the full row first.
fn sign_test(wins: usize, losses: usize) -> f64 {
    if wins == 0 {
        return 1.0;
    }
    let n = wins + losses;
    let mut counts = vec![0u128; losses + 1];
    counts[0] = 1;
    for row in 1..=n {
        for k in (1..=row.min(losses)).rev() {
            counts[k] += counts[k - 1];
        }
    }
    counts.iter().sum::<u128>() as f64 / 2f64.powi(n as i32)
}

#[cfg(test)]
mod tests;
