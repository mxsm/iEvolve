//! Retry ceilings and additional work charged to each pinned pack.
use ievolve_policy::pack::Budget;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

type Fingerprint = [u8; 32];
type Diagnostic = (Option<i64>, Fingerprint);

fn fingerprint(text: &str) -> Fingerprint {
    Sha256::digest(text).into()
}

// terminal::update combines stdout and stderr. Keep every byte of that
// diagnostic and its exit status, independent of host timing and JSON layout.
fn diagnostic(error: &str) -> Diagnostic {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(error)
        && let (Some(exit), Some(output)) = (value["exit"].as_i64(), value["output"].as_str())
    {
        (Some(exit), fingerprint(output))
    } else {
        (None, fingerprint(error))
    }
}

#[derive(Default)]
struct Spent {
    tokens: u64,
    elapsed: Duration,
}

#[derive(Default)]
pub(crate) struct Limits {
    failures: BTreeMap<Fingerprint, BTreeMap<Diagnostic, u64>>,
    spent: BTreeMap<String, Spent>,
}

impl Limits {
    /// Record once per failed attempt with the strictest matching limit.
    /// A true result stops the run before another retry can begin.
    pub(crate) fn failure(&mut self, command: &str, error: &str, max: u32) -> bool {
        let count = self
            .failures
            .entry(fingerprint(command))
            .or_default()
            .entry(diagnostic(error))
            .or_default();
        *count = count.saturating_add(1);
        *count > u64::from(max)
    }

    pub(crate) fn success(&mut self, command: &str) {
        self.failures.remove(&fingerprint(command));
    }

    /// Charge the pack's upper bound before dispatch. The task meter still
    /// reserves and settles each model attempt against the shared balance.
    pub(crate) fn reserve(&mut self, id: &str, budget: Budget, tokens: u64) -> bool {
        let spent = self.spent.entry(id.to_owned()).or_default();
        let total = spent.tokens.saturating_add(tokens);
        if total > u64::from(budget.extra_tokens) {
            return false;
        }
        spent.tokens = total;
        true
    }

    /// Cap a question or check by both remaining windows. Never round a
    /// partial second up or rebuild the task deadline from rounded seconds.
    pub(crate) fn deadline(
        &self,
        id: &str,
        budget: Budget,
        now: Instant,
        task_deadline: Instant,
    ) -> Option<Instant> {
        let used = self.spent.get(id).map_or(Duration::ZERO, |s| s.elapsed);
        let remaining = Duration::from_secs(u64::from(budget.extra_seconds)).saturating_sub(used);
        let window = remaining.min(task_deadline.saturating_duration_since(now));
        let end = now.checked_add(window)?;
        (end > now).then_some(end)
    }

    /// Include failed and timed-out attempts in the same pack's next window.
    pub(crate) fn elapsed(&mut self, id: &str, duration: Duration) {
        let spent = self.spent.entry(id.to_owned()).or_default();
        spent.elapsed = spent.elapsed.saturating_add(duration);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUDGET: Budget = Budget {
        extra_tokens: 10,
        extra_seconds: 2,
    };

    #[test]
    fn stop_before_the_next_retry_would_exceed_the_limit() {
        let mut limits = Limits::default();
        assert!(limits.failure("lint", "unused", 0));
        assert!(!limits.failure("test", "missing field", 2));
        assert!(!limits.failure("test", "missing field", 2));
        assert!(limits.failure("test", "missing field", 2));
    }

    #[test]
    fn command_exit_and_diagnostic_identify_an_error_across_attempts() {
        let mut limits = Limits::default();
        let first = r#"{"exit":1,"output":"expected 4\n","duration_ms":20}"#;
        let again = r#"{"output":"expected 4\n","exit":1,"duration_ms":11,"started_ms":123}"#;
        let code = r#"{"exit":2,"output":"expected 4\n"}"#;
        let text = r#"{"exit":1,"output":"expected 5\n"}"#;
        assert!(!limits.failure("test a", first, 1));
        assert!(!limits.failure("test b", first, 1));
        assert!(!limits.failure("test a", code, 1));
        assert!(!limits.failure("test a", text, 1));
        assert!(limits.failure("test a", again, 1));
        limits.success("test a");
        assert!(!limits.failure("test a", first, 1));
        assert!(!limits.failure("test a", code, 1));
        assert!(limits.failure("test b", again, 1));
    }

    #[test]
    fn unstructured_failures_keep_their_distinct_messages() {
        let mut limits = Limits::default();
        for error in [
            "not approved",
            "interrupted",
            r#"{"exit":1}"#,
            r#"{"exit":2}"#,
        ] {
            assert!(!limits.failure("test", error, 1));
            assert!(limits.failure("test", error, 1));
        }
    }

    #[test]
    fn omitted_budget_grants_no_extra_tokens_or_time() {
        let mut limits = Limits::default();
        let now = Instant::now();
        let task = now + Duration::from_secs(10);
        assert!(!limits.reserve("a", Budget::default(), 1));
        assert_eq!(limits.deadline("a", Budget::default(), now, task), None);
    }

    #[test]
    fn token_charges_accumulate_per_pack_and_failed_reservations_cost_nothing() {
        let mut limits = Limits::default();
        assert!(limits.reserve("a", BUDGET, 4));
        assert!(!limits.reserve("a", BUDGET, 7));
        assert!(limits.reserve("a", BUDGET, 6));
        assert!(!limits.reserve("a", BUDGET, 1));
        assert!(limits.reserve("b", BUDGET, 10));
    }

    #[test]
    fn a_large_charge_cannot_wrap_or_truncate_to_fit() {
        let mut limits = Limits::default();
        let budget = Budget {
            extra_tokens: u32::MAX,
            ..BUDGET
        };
        assert!(limits.reserve("a", budget, 1));
        assert!(!limits.reserve("a", budget, u64::MAX));
        assert!(!limits.reserve("a", budget, u64::from(u32::MAX)));
        assert!(limits.reserve("a", budget, u64::from(u32::MAX) - 1));
        assert!(!limits.reserve("a", budget, 1));
    }

    #[test]
    fn questions_and_checks_share_the_pack_clock_without_rounding() {
        let mut limits = Limits::default();
        let now = Instant::now();
        let task = now + Duration::from_secs(30);
        limits.elapsed("a", Duration::from_millis(750));
        limits.elapsed("a", Duration::from_millis(1100));
        assert_eq!(
            limits.deadline("a", BUDGET, now, task),
            Some(now + Duration::from_millis(150))
        );
        limits.elapsed("a", Duration::from_millis(150));
        assert_eq!(limits.deadline("a", BUDGET, now, task), None);
        limits.elapsed("a", Duration::MAX);
        assert_eq!(limits.deadline("a", BUDGET, now, task), None);
        assert_eq!(
            limits.deadline("b", BUDGET, now, task),
            Some(now + Duration::from_secs(2))
        );
    }

    #[test]
    fn the_pack_cannot_extend_or_reopen_the_task_window() {
        let limits = Limits::default();
        let now = Instant::now();
        let task = now + Duration::from_millis(150);
        let budget = Budget {
            extra_seconds: u32::MAX,
            ..BUDGET
        };
        assert_eq!(limits.deadline("a", budget, now, task), Some(task));
        assert_eq!(limits.deadline("a", budget, task, task), None);
        assert_eq!(limits.deadline("a", budget, task, now), None);
    }
}
