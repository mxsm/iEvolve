//! One controller owns the active run. A new token on every transition
//! makes an old button press harmless after resume, repair or session change.
use super::Control;
use ievolve_core::{AgentEvent, RunError};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::time::{Instant, sleep_until};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PauseState {
    #[default]
    Inactive,
    Running(u64),
    Requested,
    Paused(u64),
}

fn token() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub(crate) struct Active<'a>(Option<&'a Control>);

impl Active<'_> {
    // Release atomically with respect to the last possible pause request.
    pub(crate) fn finish(&mut self) -> bool {
        if let Some(control) = self.0
            && let PauseState::Running(id) = control.pause_state()
            && control.transition(PauseState::Running(id), PauseState::Inactive)
        {
            self.0 = None;
            return true;
        }
        false
    }
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        if let Some(control) = self.0 {
            control.pause.send_replace(PauseState::Inactive);
        }
    }
}

impl Control {
    pub fn pause_state(&self) -> PauseState {
        if self.cancelled() {
            PauseState::Inactive
        } else {
            *self.pause.borrow()
        }
    }

    pub fn pause_pending(&self) -> bool {
        matches!(
            *self.pause.borrow(),
            PauseState::Requested | PauseState::Paused(_)
        )
    }

    fn transition(&self, from: PauseState, to: PauseState) -> bool {
        self.pause.send_if_modified(|state| {
            if *state != from || self.cancelled() {
                return false;
            }
            *state = to;
            true
        })
    }

    pub fn request_pause(&self, current: u64) -> bool {
        self.transition(PauseState::Running(current), PauseState::Requested)
    }

    pub fn resume_paused(&self, current: u64) -> bool {
        self.transition(PauseState::Paused(current), PauseState::Running(token()))
    }

    pub(crate) fn enter_run(&self) -> Result<Active<'_>, RunError> {
        if self.transition(PauseState::Inactive, PauseState::Running(token())) {
            Ok(Active(Some(self)))
        } else {
            self.check()?;
            Err(crate::error("control_in_use"))
        }
    }

    pub(crate) async fn pause_boundary(
        &self,
        deadline: Instant,
        emit: &mut (impl FnMut(AgentEvent) -> Result<(), RunError> + Send),
    ) -> Result<(), RunError> {
        while self.pause_pending() {
            self.check()?;
            crate::check_time(deadline)?;
            let paused = PauseState::Paused(token());
            if !self.transition(PauseState::Requested, paused) {
                self.check()?;
                return Err(crate::error("control_in_use"));
            }
            emit(AgentEvent::Paused)?;
            let mut state = self.pause.subscribe();
            tokio::select! {
                biased;
                () = self.wait_cancelled() => return Err(crate::error("interrupted")),
                () = sleep_until(deadline) => return Err(crate::error("time_limit")),
                result = state.wait_for(|s| *s != paused) => {
                    result.map_err(|_| crate::error("interrupted"))?;
                }
            }
            self.check()?;
            emit(AgentEvent::Resumed)?;
        }
        Ok(())
    }
}
