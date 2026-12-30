//! A run uses one monotonic origin, including across repair attempts.
use ievolve_core::{AgentEvent, CallMetrics, RunError, Timing, TimingOutcome, Work};
use std::{
    future::poll_fn,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::time::Instant;

#[derive(Clone)]
pub struct Timeline {
    run: u64,
    origin: Instant,
    turn: Arc<AtomicU64>,
    pub(super) model: bool,
}

pub fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

pub fn outcome<T>(result: &Result<T, RunError>) -> TimingOutcome {
    match result {
        Ok(_) => TimingOutcome::Completed,
        Err(e) if e.code == "interrupted" => TimingOutcome::Cancelled,
        Err(_) => TimingOutcome::Failed,
    }
}

impl Timeline {
    pub fn new(run: u64, model: bool) -> Self {
        Self {
            run,
            origin: Instant::now(),
            turn: Arc::default(),
            model,
        }
    }

    pub(super) fn advance(&self) {
        self.turn.fetch_add(1, Ordering::Relaxed);
    }

    pub fn event(
        &self,
        start: Instant,
        elapsed: Duration,
        outcome: TimingOutcome,
        work: Work,
    ) -> AgentEvent {
        AgentEvent::Timing(Timing {
            version: 1,
            run: self.run,
            turn: self.turn.load(Ordering::Relaxed),
            start_ms: millis(start.saturating_duration_since(self.origin)),
            elapsed_ms: millis(elapsed),
            outcome,
            work,
        })
    }

    pub fn finish<T>(&self, result: &Result<T, RunError>) -> AgentEvent {
        self.event(
            self.origin,
            self.origin.elapsed(),
            outcome(result),
            Work::Run,
        )
    }
}

/// A spawned future may move between executor threads. Bind the counter to
/// each poll and hand it to any blocking work created during that poll.
pub async fn measure<T>(scope: &CallMetrics, work: impl Future<Output = T>) -> T {
    let mut work = std::pin::pin!(work);
    poll_fn(|cx| scope.enter(|| work.as_mut().poll(cx))).await
}
