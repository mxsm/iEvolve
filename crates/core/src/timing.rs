//! Local diagnostic types. Call and check numbers are host-assigned ordinals,
//! never provider-generated IDs, tool arguments or user-supplied check labels.
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timing {
    pub version: u8,
    pub run: u64,
    pub turn: u64,
    pub start_ms: u64,
    pub elapsed_ms: u64,
    pub outcome: TimingOutcome,
    pub work: Work,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimingOutcome {
    Completed,
    Failed,
    Cancelled,
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum Work {
    Model,
    Tool {
        call: usize,
        queued_ms: u64,
        running_ms: u64,
        approval_ms: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        child: Option<String>,
    },
    Verification {
        check: usize,
        snapshot: String,
        running_ms: u64,
        approval_ms: u64,
    },
    Run,
}

#[derive(Default)]
struct Measured {
    approval: Duration,
    child: Option<String>,
}

/// A shareable, per-operation counter. A worker can move between threads and
/// delegate blocking work. Install it for just one poll or blocking job.
#[derive(Clone, Default)]
pub struct CallMetrics(Arc<Mutex<Measured>>);

thread_local! {
    static CURRENT: RefCell<Option<CallMetrics>> = const { RefCell::new(None) };
}

struct Restore(Option<CallMetrics>);

impl Drop for Restore {
    fn drop(&mut self) {
        CURRENT.replace(self.0.take());
    }
}

impl CallMetrics {
    pub fn enter<T>(&self, job: impl FnOnce() -> T) -> T {
        let _restore = Restore(CURRENT.replace(Some(self.clone())));
        job()
    }

    /// Attach the caller's counter to a blocking worker, restoring any prior
    /// scope even if the job panics.
    pub fn carry<T>(job: impl FnOnce() -> T) -> impl FnOnce() -> T {
        let caller = CURRENT.with_borrow(Clone::clone);
        move || {
            let _restore = Restore(CURRENT.replace(caller));
            job()
        }
    }

    pub fn waited(duration: Duration) {
        CURRENT.with_borrow(|current| {
            if let Some(scope) = current {
                let mut data = scope.0.lock().unwrap_or_else(PoisonError::into_inner);
                data.approval = data.approval.saturating_add(duration);
            }
        });
    }

    /// Only the host creating a child session supplies this identifier.
    pub fn child(id: &str) {
        if id.len() != 32
            || !id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return;
        }
        CURRENT.with_borrow(|current| {
            if let Some(scope) = current {
                let mut data = scope.0.lock().unwrap_or_else(PoisonError::into_inner);
                data.child = Some(id.to_owned());
            }
        });
    }

    pub fn measured(&self) -> (Duration, Option<String>) {
        let data = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        (data.approval, data.child.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocking_work_retains_only_the_call_that_created_it() -> std::thread::Result<()> {
        let parent = CallMetrics::default();
        let other = CallMetrics::default();
        let job =
            parent.enter(|| CallMetrics::carry(|| CallMetrics::waited(Duration::from_millis(12))));
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    other.enter(|| {
                        job();
                        CallMetrics::child("00000000000000000000000000000007");
                        CallMetrics::child("sentinel");
                    })
                })
                .join()
        })?;
        CallMetrics::waited(Duration::from_secs(1));
        assert_eq!(parent.measured(), (Duration::from_millis(12), None));
        assert_eq!(
            other.measured(),
            (
                Duration::ZERO,
                Some("00000000000000000000000000000007".into())
            )
        );
        Ok(())
    }
}
