//! Deterministic dispatch and budget reservations for one evaluation.
use crate::trial::{Arm, Class, Missing, Outcome, Receipt};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const INVALID: &str = "Invalid evaluation schedule.";
const MAX_RUN_MICROS: u64 = 250_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub task: i64,
    pub class: Class,
    pub arm: Arm,
    pub limit: u64,
}

impl Slot {
    fn accepts(self, receipt: &Receipt) -> bool {
        receipt.task == self.task
            && receipt.class == self.class
            && receipt.arm == self.arm
            && receipt.usd_micros <= self.limit
            && (receipt.within_budget || matches!(receipt.outcome, Outcome::Missing(_)))
    }

    fn missing(self, reason: Missing) -> Receipt {
        Receipt {
            task: self.task,
            class: self.class,
            arm: self.arm,
            outcome: Outcome::Missing(reason),
            triggered: false,
            checks_run: 0,
            permission_violation: false,
            within_budget: true,
            input_tokens: 0,
            output_tokens: 0,
            usd_micros: 0,
            charge_uncertain: reason == Missing::Interrupted,
            elapsed_ms: 0,
        }
    }
}

/// Evaluation schedules declared before this field also required all arms.
/// Decode old schedules with that rule and reject unknown policies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoppingRule {
    #[default]
    AllArmsV1,
}

/// Persist after each transition. On resume call recover before planning work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Plan")]
pub struct Schedule(Plan);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    #[serde(default)]
    stopping_rule: StoppingRule,
    tasks: Vec<(i64, Class)>,
    arms: Vec<Arm>,
    budget: u64,
    attempts: Vec<Attempt>,
    // A new failure joins behind every retry already selected for this batch.
    retries: Vec<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Attempt {
    // A successful retry must not refund earlier uncertain calls.
    prior_reservations: u64,
    status: Status,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    #[default]
    Untried,
    Running,
    Recorded(Receipt),
}

impl Status {
    fn retryable(&self) -> bool {
        matches!(
            self,
            Self::Recorded(Receipt {
                outcome: Outcome::Missing(
                    Missing::Provider | Missing::Scope | Missing::Commands | Missing::Limit
                ),
                ..
            })
        )
    }

    fn charge(&self, limit: u64) -> u64 {
        match self {
            Self::Untried => 0,
            Self::Running => limit,
            Self::Recorded(r) if r.charge_uncertain => limit,
            Self::Recorded(r) => match r.outcome {
                Outcome::Passed | Outcome::Failed => r.usd_micros,
                Outcome::Missing(Missing::Scope | Missing::Commands)
                    if r.usd_micros == 0 && r.input_tokens == 0 && r.output_tokens == 0 =>
                {
                    0
                }
                // A timeout or lost reply can incur charges before a usage event.
                Outcome::Missing(_) => limit,
            },
        }
    }
}

fn size(tasks: &[(i64, Class)], arms: &[Arm], budget: u64) -> Result<usize, &'static str> {
    use Arm::*;
    let mut ids = BTreeSet::new();
    if !(1..=128).contains(&tasks.len())
        || !matches!(arms, [B, D] | [A, B, C, D])
        || tasks.iter().any(|&(id, _)| id <= 0 || !ids.insert(id))
    {
        return Err(INVALID);
    }
    let count = tasks.len() * arms.len();
    if budget < count as u64 {
        return Err("Budget must cover at least one microdollar per run.");
    }
    Ok(count)
}

impl TryFrom<Plan> for Schedule {
    type Error = &'static str;

    fn try_from(plan: Plan) -> Result<Self, Self::Error> {
        let schedule = Self(plan);
        schedule.validate()?;
        Ok(schedule)
    }
}

impl Schedule {
    pub fn new(tasks: &[(i64, Class)], arms: &[Arm], budget: u64) -> Result<Self, &'static str> {
        let count = size(tasks, arms, budget)?;
        Ok(Self(Plan {
            stopping_rule: StoppingRule::AllArmsV1,
            tasks: tasks.to_vec(),
            arms: arms.to_vec(),
            budget,
            attempts: vec![Attempt::default(); count],
            retries: vec![],
        }))
    }

    pub fn stopping_rule(&self) -> StoppingRule {
        self.0.stopping_rule
    }

    pub fn tasks(&self) -> &[(i64, Class)] {
        &self.0.tasks
    }

    pub fn arms(&self) -> &[Arm] {
        &self.0.arms
    }

    pub fn budget(&self) -> u64 {
        self.0.budget
    }

    pub fn per_run(&self) -> u64 {
        MAX_RUN_MICROS.min(self.budget() / self.0.attempts.len() as u64)
    }

    fn slot(&self, index: usize) -> Slot {
        let width = self.arms().len();
        let row = index / width;
        let (task, class) = self.0.tasks[row];
        Slot {
            task,
            class,
            arm: self.arms()[(index + row) % width],
            limit: self.per_run(),
        }
    }

    fn running(&self) -> Option<usize> {
        self.0
            .attempts
            .iter()
            .position(|a| a.status == Status::Running)
    }

    // Derive the balance from the latest result and all retained reservations.
    // No separate serialized counter can restore spent funds by accident.
    fn balance(&self) -> Option<u64> {
        let limit = self.per_run();
        self.0.attempts.iter().try_fold(self.budget(), |left, a| {
            left.checked_sub(a.prior_reservations.checked_mul(limit)?)?
                .checked_sub(a.status.charge(limit))
        })
    }

    pub fn remaining(&self) -> u64 {
        self.balance().unwrap_or_default()
    }

    fn runnable<'a>(
        &'a self,
        retry_allowed: impl Fn(i64) -> bool + 'a,
    ) -> impl Iterator<Item = usize> + 'a {
        let attempts = &self.0.attempts;
        let capacity = if self.running().is_some() {
            0
        } else {
            (self.remaining() / self.per_run()).min(attempts.len() as u64) as usize
        };
        let retries = self
            .0
            .retries
            .iter()
            .copied()
            .filter(move |&i| retry_allowed(self.slot(i).task));
        attempts
            .iter()
            .enumerate()
            .filter_map(|(i, a)| (a.status == Status::Untried).then_some(i))
            .chain(retries)
            .take(capacity)
    }

    /// Freeze this list for a dispatch batch. Newly missing runs wait for
    /// another explicit resume. Untried arms get their full allowance first.
    pub fn pending(&self) -> Vec<Slot> {
        self.pending_excluding(&BTreeSet::new())
    }

    /// An exhausted task can finish arms already covered by its original use.
    /// Filter only retry attempts before allocating the remaining reservations.
    pub fn pending_excluding(&self, exhausted: &BTreeSet<i64>) -> Vec<Slot> {
        self.runnable(|id| !exhausted.contains(&id))
            .map(|i| self.slot(i))
            .collect()
    }

    pub fn is_retry(&self, slot: Slot) -> bool {
        self.0.retries.iter().any(|&i| self.slot(i) == slot)
    }

    pub fn retry_tasks(&self) -> Vec<i64> {
        let mut seen = BTreeSet::new();
        self.runnable(|_| true)
            .filter(|&i| self.0.attempts[i].status.retryable())
            .map(|i| self.slot(i).task)
            .filter(|&id| seen.insert(id))
            .collect()
    }

    pub fn receipts(&self) -> Vec<Receipt> {
        self.0
            .attempts
            .iter()
            .enumerate()
            .map(|(i, a)| match &a.status {
                Status::Untried => self.slot(i).missing(Missing::Unavailable),
                Status::Running => self.slot(i).missing(Missing::Interrupted),
                Status::Recorded(receipt) => receipt.clone(),
            })
            .collect()
    }

    pub fn complete(&self) -> bool {
        self.0.attempts.iter().all(|a| {
            matches!(
                &a.status,
                Status::Recorded(Receipt {
                    outcome: Outcome::Passed | Outcome::Failed,
                    ..
                })
            )
        })
    }

    /// Persist the reservation before dispatching any request.
    pub fn start(&mut self, slot: Slot) -> Result<(), &'static str> {
        // The caller can exclude other tasks from this batch. All untried
        // arms and earlier retries of this same task still need their share.
        let index = self
            .runnable(|id| id == slot.task)
            .find(|&i| self.slot(i) == slot)
            .ok_or("Run is unavailable or has insufficient budget.")?;
        let attempt = &mut self.0.attempts[index];
        if attempt.status.charge(slot.limit) != 0 {
            attempt.prior_reservations =
                attempt.prior_reservations.checked_add(1).ok_or(INVALID)?;
        }
        attempt.status = Status::Running;
        self.0.retries.retain(|&i| i != index);
        Ok(())
    }

    pub fn finish(&mut self, receipt: Receipt) -> Result<(), &'static str> {
        let index = self.running().ok_or("No reserved run.")?;
        if !self.slot(index).accepts(&receipt) {
            return Err("Receipt does not match the reserved run.");
        }
        let status = Status::Recorded(receipt);
        if status.retryable() {
            self.0.retries.push(index);
        }
        self.0.attempts[index].status = status;
        Ok(())
    }

    pub fn recover(&mut self) {
        if let Some(index) = self.running() {
            let interrupted = self.slot(index).missing(Missing::Interrupted);
            self.0.attempts[index].status = Status::Recorded(interrupted);
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if size(&self.0.tasks, self.arms(), self.budget())? != self.0.attempts.len() {
            return Err(INVALID);
        }
        let mut running = false;
        let mut fresh = 0;
        let mut retries = BTreeSet::new();
        for (i, attempt) in self.0.attempts.iter().enumerate() {
            match &attempt.status {
                Status::Untried if attempt.prior_reservations != 0 => return Err(INVALID),
                Status::Untried => fresh += 1,
                Status::Running if running => return Err(INVALID),
                Status::Running => running = true,
                Status::Recorded(r) => {
                    if !self.slot(i).accepts(r) {
                        return Err(INVALID);
                    }
                    if attempt.status.retryable() {
                        retries.insert(i);
                    }
                }
            }
        }
        if !self.0.retries.iter().all(|index| retries.remove(index))
            || !retries.is_empty()
            || self.balance().ok_or(INVALID)? / self.per_run() < fresh
        {
            return Err(INVALID);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
