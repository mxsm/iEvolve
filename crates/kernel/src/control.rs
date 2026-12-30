use ievolve_core::{ModelProvider, ModelRequest, RunError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::watch;

type Boundary =
    dyn Fn(&dyn ModelProvider, &mut ModelRequest) -> Result<Option<String>, RunError> + Send + Sync;

/// Shared for one run. Cancellation stays set even if it precedes subscription.
#[derive(Clone, Default)]
pub struct Control {
    messages: Arc<Mutex<Vec<String>>>,
    stop: watch::Sender<bool>,
    pub(super) pause: watch::Sender<crate::PauseState>,
    parent_stop: Option<watch::Sender<bool>>,
    pub(super) boundary: Option<Arc<Boundary>>,
    pub(super) timeline: Option<crate::timing::Timeline>,
}

impl Control {
    /// A subagent has its own steering queue and observes parent cancellation.
    pub fn child(&self) -> Self {
        Self {
            parent_stop: Some(self.stop.clone()),
            ..Self::default()
        }
    }

    pub fn with_timeline(mut self, timeline: crate::timing::Timeline) -> Self {
        self.timeline = Some(timeline);
        self
    }

    pub fn with_boundary(
        mut self,
        prepare: impl Fn(&dyn ModelProvider, &mut ModelRequest) -> Result<Option<String>, RunError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.boundary = Some(Arc::new(prepare));
        self
    }
    fn pending(&self) -> MutexGuard<'_, Vec<String>> {
        self.messages.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn steer(&self, text: String) {
        self.pending().push(text);
    }

    pub fn take_pending(&self) -> Vec<String> {
        std::mem::take(&mut *self.pending())
    }

    pub(super) fn has_pending(&self) -> bool {
        !self.pending().is_empty()
    }

    pub fn cancel(&self) {
        self.stop.send_replace(true);
    }

    pub fn cancelled(&self) -> bool {
        *self.stop.borrow() || self.parent_stop.as_ref().is_some_and(|stop| *stop.borrow())
    }

    pub(super) fn check(&self) -> Result<(), RunError> {
        if self.cancelled() {
            return Err(crate::error("interrupted"));
        }
        Ok(())
    }

    /// Wake outstanding work when this run or its parent stops.
    pub async fn wait_cancelled(&self) {
        async fn stopped(signal: &watch::Sender<bool>) {
            let _ = signal.subscribe().wait_for(|&stop| stop).await;
        }
        if let Some(parent) = &self.parent_stop {
            tokio::select! {
                () = stopped(parent) => {}
                () = stopped(&self.stop) => {}
            }
        } else {
            stopped(&self.stop).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn child_isolates_steering_boundary_and_local_cancellation() {
        let parent = Control::default().with_boundary(|_, _| Ok(None));
        parent.steer("before".into());
        let child = parent.child();
        let sibling = parent.child();
        parent.steer("during".into());
        child.steer("private".into());
        assert_eq!(child.clone().take_pending(), ["private"]);
        assert!(sibling.take_pending().is_empty());
        assert_eq!(parent.take_pending(), ["before", "during"]);
        assert!(child.boundary.is_none());
        child.cancel();
        assert!(child.cancelled());
        assert!(!parent.cancelled());
        assert!(!sibling.cancelled());
    }

    #[tokio::test(start_paused = true)]
    async fn cancellation_reaches_all_children() -> Result<(), tokio::time::error::Elapsed> {
        let parent = Control::default();
        let first = parent.child();
        let second = parent.child();
        let third = parent.child();
        let cancel = async {
            tokio::task::yield_now().await;
            first.cancel();
            first.wait_cancelled().await;
            assert!(!parent.cancelled());
            assert!(!second.cancelled());
            assert!(!third.cancelled());
            parent.cancel();
        };
        tokio::time::timeout(Duration::from_secs(1), async {
            tokio::join!(
                first.wait_cancelled(),
                second.wait_cancelled(),
                third.wait_cancelled(),
                cancel
            );
            assert!(second.cancelled() && third.cancelled());
            let late = parent.child();
            assert!(late.cancelled());
            late.wait_cancelled().await;
        })
        .await
    }
}
