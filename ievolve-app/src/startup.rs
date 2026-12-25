//! Coordinate first paint, playback and the startup fallback.

use std::{
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager, Runtime};

use crate::main_window::{self, MAIN, SPLASH};

// Leave headroom for the OS to display the window before the eight-second limit.
const GIVE_UP_AFTER: Duration = Duration::from_millis(7_400);

#[derive(Clone, Copy)]
pub enum Step {
    Created,
    UiReady,
    SplashFinished,
    Timeout,
    Reopen,
}

#[derive(Default)]
struct Progress {
    created: bool,
    ready: bool,
    finished: bool,
    shown: bool,
}

impl Progress {
    fn advance(&mut self, step: Step) -> bool {
        match step {
            Step::Created => self.created = true,
            Step::UiReady => self.ready = true,
            Step::SplashFinished => self.finished = true,
            Step::Timeout | Step::Reopen => (self.ready, self.finished) = (true, true),
        }
        // Never destroy the splash while the other WebView2 windows are being built.
        let show = self.created
            && self.ready
            && self.finished
            && (!self.shown || matches!(step, Step::Reopen));
        self.shown |= show;
        show
    }
}

#[derive(Default)]
pub struct Startup(Mutex<Progress>);

pub fn advance<R: Runtime>(app: &AppHandle<R>, step: Step) {
    let show = app
        .state::<Startup>()
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .advance(step);
    if show {
        let _ = main_window::focus(app, MAIN);
        if let Some(splash) = app.get_webview_window(SPLASH) {
            let _ = splash.destroy();
        }
    }
}

pub fn watchdog(app: AppHandle, started: Instant) {
    thread::spawn(move || {
        thread::sleep(GIVE_UP_AFTER.saturating_sub(started.elapsed()));
        advance(&app, Step::Timeout);
    });
}

#[cfg(test)]
mod tests {
    use super::{Duration, GIVE_UP_AFTER, Progress, Step::*};

    #[test]
    fn waits_for_both_signals_in_any_order_and_does_not_steal_focus() {
        for (first, second) in [(UiReady, SplashFinished), (SplashFinished, UiReady)] {
            let mut state = Progress::default();
            assert!(!state.advance(Created));
            assert!(!state.advance(first));
            assert!(!state.advance(first));
            assert!(state.advance(second));
            assert!(!state.advance(second));
            assert!(!state.advance(Timeout));
            assert!(state.advance(Reopen));
        }
    }

    #[test]
    fn timeout_works_with_zero_or_one_signal() {
        assert!(GIVE_UP_AFTER < Duration::from_secs(8));
        for partial in [None, Some(UiReady), Some(SplashFinished)] {
            let mut state = Progress::default();
            assert!(!state.advance(Created));
            if let Some(step) = partial {
                assert!(!state.advance(step));
            }
            assert!(state.advance(Timeout));
            assert!(!state.advance(UiReady));
            assert!(!state.advance(SplashFinished));
        }
    }

    #[test]
    fn early_reports_and_second_launch_are_latched_during_creation() {
        for step in [Reopen, Timeout, SplashFinished] {
            let mut state = Progress::default();
            assert!(!state.advance(UiReady));
            assert!(!state.advance(step));
            assert!(state.advance(Created));
        }
    }
}
