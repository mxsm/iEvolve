//! Protects a choice from keys that were meant for something else.
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

/// How long the keyboard has to rest after a choice becomes visible.
const REST: Duration = Duration::from_millis(500);

/// Discards keys until the choice is on the screen and the keyboard rests.
#[derive(Debug, Default)]
pub(crate) struct Gate {
    /// When the choice was drawn, or when the last discarded key arrived.
    since: Cell<Option<Instant>>,
    open: Cell<bool>,
}

impl Gate {
    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    /// The choice is on the screen now.
    pub fn drawn(&self, now: Instant) {
        if self.since.get().is_none() {
            self.since.set(Some(now));
        }
    }

    /// The choice left the screen, or a paste arrived.
    pub fn close(&self) {
        self.since.set(None);
        self.open.set(false);
    }

    /// Return whether a key counts.
    pub fn accepts(&self, now: Instant) -> bool {
        if !self.open.get() && self.since.get().is_some() {
            self.since.set(Some(now));
        }
        self.open.get()
    }

    /// No key is waiting. Return whether this opened the gate. Time alone does
    /// not open it, because keys can wait while the interface is busy.
    pub fn rest(&self, now: Instant) -> bool {
        let rested = |since| now.duration_since(since) >= REST;
        let opens = !self.open.get() && self.since.get().is_some_and(rested);
        if opens {
            self.open.set(true);
        }
        opens
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_waits_until_it_is_visible_and_the_keyboard_rests() {
        let gate = Gate::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        // Nothing counts before the choice was drawn.
        assert!(!gate.rest(at(900)) && !gate.accepts(at(901)));
        gate.drawn(at(1000));
        assert!(!gate.rest(at(1499)));
        // Every key starts the wait again. Later frames do not.
        assert!(!gate.accepts(at(1499)));
        gate.drawn(at(1600));
        assert!(!gate.rest(at(1998)));
        // A key can wait longer than half a second in a busy interface.
        assert!(!gate.accepts(at(2600)) && !gate.rest(at(3099)));
        assert!(gate.rest(at(3100)) && gate.is_open() && !gate.rest(at(3101)));
        assert!(gate.accepts(at(3102)));
        gate.close();
        assert!(!gate.accepts(at(9000)) && !gate.rest(at(9001)));
    }
}
