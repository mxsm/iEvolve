use ievolve_core::RunError;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::watch;

/// Shared for one run. Cancellation stays set even if it precedes subscription.
#[derive(Clone, Default)]
pub struct Control {
    messages: Arc<Mutex<Vec<String>>>,
    stop: watch::Sender<bool>,
}

impl Control {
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
        *self.stop.borrow()
    }

    pub(super) fn check(&self) -> Result<(), RunError> {
        if self.cancelled() {
            return Err(crate::error("interrupted"));
        }
        Ok(())
    }

    pub(super) async fn wait_cancelled(&self) {
        let _ = self.stop.subscribe().wait_for(|&stop| stop).await;
    }
}
