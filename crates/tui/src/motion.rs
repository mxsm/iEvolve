//! Pure sampling of a monotonic clock. Slow frames skip ahead without replay.
use ratatui::style::Color;
use std::time::{Duration, Instant};

pub const AMBER: Color = Color::Rgb(255, 170, 95);
const INTRO: [Color; 4] = [
    Color::Rgb(146, 94, 54),
    Color::Rgb(189, 118, 64),
    Color::Rgb(223, 146, 78),
    AMBER,
];
const INTRO_MS: u64 = 80;
const DELAY: Duration = Duration::from_millis(150);
const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const FRAME_MS: u64 = 100;

/// Anchor the first spinner glyph 500 ms after the last streamed delta.
/// The clock adds DELAY to every focus, including this one.
pub(crate) fn reply_focus(delta: Instant) -> Instant {
    delta
        .checked_add(Duration::from_millis(500).saturating_sub(DELAY))
        .unwrap_or(delta)
}

/// Filter only the activity caption. The transcript, input and permission
/// prompts always consume the original events without waiting for a timer.
#[derive(Default)]
pub(crate) struct Handoff {
    phase: Option<ievolve_runtime::Phase>,
    working: Option<Instant>,
    tool: Option<(Instant, Instant)>,
}

impl Handoff {
    /// A prompt hides the activity line. Time spent deciding must not
    /// qualify a transient caption for display on the first frame back.
    pub fn pause(&mut self) {
        self.working = None;
        self.tool = None;
    }

    pub fn sample(
        &mut self,
        now: Instant,
        phase: ievolve_runtime::Phase,
        tool: Option<Instant>,
    ) -> (ievolve_runtime::Phase, bool) {
        use ievolve_runtime::Phase;
        const HOLD: Duration = Duration::from_millis(120);
        if phase != Phase::Working {
            self.working = None;
            self.phase = Some(phase);
        } else if tool.is_some() {
            self.working = None;
        } else if now.saturating_duration_since(*self.working.get_or_insert(now)) >= HOLD {
            self.phase = Some(phase);
        }
        let show_tool = if let Some(id) = tool {
            if self.tool.is_none_or(|(previous, _)| previous != id) {
                self.tool = Some((id, now));
            }
            self.tool
                .is_some_and(|(_, since)| now.saturating_duration_since(since) >= HOLD)
        } else {
            self.tool = None;
            false
        };
        (self.phase.unwrap_or(phase), show_tool)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MotionFrame {
    pub stage_seconds: Option<u64>,
    pub hide_tool: bool,
    pub nucleus: Color,
    pub spinner: Option<&'static str>,
    pub elapsed: Option<u64>,
}

impl Default for MotionFrame {
    fn default() -> Self {
        Self {
            hide_tool: false,
            stage_seconds: None,
            nucleus: AMBER,
            spinner: None,
            elapsed: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Phase(ievolve_runtime::Phase),
    Tool(Instant),
    Reply,
}

#[derive(Default)]
pub struct Clock {
    stage: Option<(Stage, Duration, Option<Instant>)>,
    intro: Option<Instant>,
    run: Option<Instant>,
}

impl Clock {
    pub fn open(now: Instant) -> Self {
        Self {
            stage: None,
            intro: Some(now),
            run: None,
        }
    }

    pub fn skip_intro(&mut self) {
        self.intro = None;
    }

    pub fn start(&mut self, now: Instant) {
        self.stage = None;
        self.skip_intro();
        self.run = Some(now);
    }

    /// None pauses this stage while the controller waits for user input.
    /// The run clock continues independently through the entire decision.
    pub fn stage_seconds(&mut self, now: Instant, current: Option<Stage>) -> Option<u64> {
        self.run?;
        if let Some((prior, elapsed, last)) = &mut self.stage {
            if let Some(start) = last.take() {
                *elapsed += now.saturating_duration_since(start);
            }
            let stage = current?;
            if *prior == stage {
                *last = Some(now);
                return Some(elapsed.as_secs());
            }
        }
        self.stage = Some((current?, Duration::ZERO, Some(now)));
        Some(0)
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    pub fn frame(
        &self,
        now: Instant,
        animate: bool,
        focus: Option<Instant>,
        running: bool,
    ) -> MotionFrame {
        self.sample(now, animate, focus, running).0
    }

    pub fn deadline(
        &self,
        now: Instant,
        animate: bool,
        focus: Option<Instant>,
        running: bool,
    ) -> Option<Instant> {
        self.sample(now, animate, focus, running).1
    }

    fn sample(
        &self,
        now: Instant,
        animate: bool,
        focus: Option<Instant>,
        running: bool,
    ) -> (MotionFrame, Option<Instant>) {
        let mut frame = MotionFrame::default();
        if !running
            && animate
            && let Some(opened) = self.intro
        {
            let ms = now.saturating_duration_since(opened).as_millis();
            let index = (ms / u128::from(INTRO_MS)).min((INTRO.len() - 1) as u128) as usize;
            frame.nucleus = INTRO[index];
            // The last frame has the same color as the static mark.
            if index + 1 < INTRO.len() {
                return (
                    frame,
                    opened.checked_add(Duration::from_millis((index as u64 + 1) * INTRO_MS)),
                );
            }
        }
        let Some(start) = self.run.filter(|_| running) else {
            return (frame, None);
        };
        let seconds = now.saturating_duration_since(start).as_secs();
        frame.elapsed = Some(seconds);
        let mut next = start.checked_add(Duration::from_secs(seconds + 1));
        // A new focus restarts only the spinner, never the run clock.
        if animate && let Some(first) = focus.unwrap_or(start).max(start).checked_add(DELAY) {
            let tick = if let Some(age) = now.checked_duration_since(first) {
                // The ten frames occupy exactly one second.
                let index = u64::from(age.subsec_millis()) / FRAME_MS;
                frame.spinner = Some(SPINNER[index as usize]);
                first.checked_add(
                    Duration::from_secs(age.as_secs())
                        + Duration::from_millis((index + 1) * FRAME_MS),
                )
            } else {
                Some(first)
            };
            next = next.into_iter().chain(tick).min();
        }
        (frame, next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_gap_animates_only_after_half_a_second_and_stops_on_new_text() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut clock = Clock::default();
        clock.start(start);
        let focus = Some(reply_focus(at(250)));
        assert_eq!(clock.frame(at(749), true, focus, true).spinner, None);
        assert_eq!(clock.deadline(at(749), true, focus, true), Some(at(750)));
        assert_eq!(clock.frame(at(750), true, focus, true).spinner, Some("⠋"));
        assert_eq!(clock.frame(at(850), true, focus, true).spinner, Some("⠙"));
        assert_eq!(
            clock
                .frame(at(850), true, Some(reply_focus(at(850))), true)
                .spinner,
            None
        );
        assert_eq!(clock.frame(at(850), false, focus, true).spinner, None);
        assert_eq!(clock.deadline(at(850), true, focus, false), None);
    }

    #[test]
    fn stage_excludes_confirmation_but_total_keeps_it_with_motion_off() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        for wait in [2, 20] {
            let mut clock = Clock::default();
            clock.start(start);
            let stage = Some(Stage::Phase(ievolve_runtime::Phase::Verifying));
            assert_eq!(clock.stage_seconds(start, stage), Some(0));
            assert_eq!(clock.stage_seconds(at(1), None), None);
            assert_eq!(clock.stage_seconds(at(1 + wait), stage), Some(1));
            assert_eq!(clock.stage_seconds(at(3 + wait), stage), Some(3));
            assert_eq!(
                clock.frame(at(3 + wait), false, None, true).elapsed,
                Some(3 + wait)
            );
            assert_eq!(
                clock.stage_seconds(at(3 + wait), Some(Stage::Reply)),
                Some(0)
            );
            clock.stop();
            assert_eq!(clock.stage_seconds(at(4 + wait), stage), None);
        }
    }

    #[test]
    fn approval_wait_does_not_age_the_working_or_tool_caption() {
        use ievolve_runtime::Phase::*;
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        for stable in [WaitingForModel, Repairing] {
            let mut h = Handoff::default();
            h.sample(start, stable, None);
            h.sample(at(10), Working, Some(start));
            assert_eq!(h.sample(at(150), Working, Some(start)), (stable, true));
            h.pause();
            assert_eq!(h.sample(at(6150), Working, Some(start)), (stable, false));
            assert_eq!(h.sample(at(6200), Working, None), (stable, false));
            h.pause();
            assert_eq!(h.sample(at(12200), Working, None), (stable, false));
            assert_eq!(h.sample(at(12290), stable, None), (stable, false));
        }
    }

    #[test]
    fn short_handoffs_preserve_the_phase_without_delaying_real_progress() {
        use ievolve_runtime::Phase::*;
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut h = Handoff::default();
        assert_eq!(h.sample(start, Verifying, None), (Verifying, false));
        assert_eq!(h.sample(at(30), Working, None), (Verifying, false));
        assert_eq!(h.sample(at(98), Repairing, None), (Repairing, false));
        assert_eq!(h.sample(at(100), Working, Some(start)), (Repairing, false));
        assert_eq!(h.sample(at(219), Working, Some(start)), (Repairing, false));
        assert_eq!(h.sample(at(220), Working, Some(start)), (Repairing, true));
        assert_eq!(
            h.sample(at(230), Working, Some(at(225))),
            (Repairing, false)
        );
        assert_eq!(h.sample(at(260), Verifying, None), (Verifying, false));
        assert_eq!(h.sample(at(300), Working, None), (Verifying, false));
        assert_eq!(h.sample(at(420), Working, None), (Working, false));
    }

    #[test]
    fn intro_brightens_once_and_input_can_end_it_immediately() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut clock = Clock::open(start);
        for (ms, index, next) in [
            (0, 0, Some(80)),
            (79, 0, Some(80)),
            (80, 1, Some(160)),
            (159, 1, Some(160)),
            (160, 2, Some(240)),
            (239, 2, Some(240)),
            (240, 3, None),
            (319, 3, None),
            (320, 3, None),
            (10000, 3, None),
        ] {
            assert_eq!(clock.frame(at(ms), true, None, false).nucleus, INTRO[index]);
            assert_eq!(clock.deadline(at(ms), true, None, false), next.map(at));
        }
        assert_eq!(
            clock.frame(start, false, None, false),
            MotionFrame::default()
        );
        assert_eq!(clock.deadline(start, false, None, false), None);
        clock.skip_intro();
        assert_eq!(
            clock.frame(at(1), true, None, false),
            MotionFrame::default()
        );
        assert_eq!(clock.deadline(at(1), true, None, false), None);
    }

    #[test]
    fn focus_sets_a_single_delayed_spinner_but_seconds_follow_the_run() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut clock = Clock::default();
        clock.start(start);
        for (ms, glyph, next) in [
            (149, None, 150),
            (150, Some("⠋"), 250),
            (249, Some("⠋"), 250),
            (250, Some("⠙"), 350),
            (999, Some("⠇"), 1000),
            (1000, Some("⠇"), 1050),
            (1050, Some("⠏"), 1150),
            (1150, Some("⠋"), 1250),
            (4389, Some("⠹"), 4450),
        ] {
            let frame = clock.frame(at(ms), true, None, true);
            assert_eq!(frame.spinner, glyph);
            assert_eq!(frame.elapsed, Some(ms / 1000));
            assert_eq!(clock.deadline(at(ms), true, None, true), Some(at(next)));
        }
        let focus = Some(at(1950));
        assert_eq!(clock.deadline(at(1950), true, focus, true), Some(at(2000)));
        assert_eq!(clock.frame(at(2099), true, focus, true).spinner, None);
        let frame = clock.frame(at(2100), true, focus, true);
        assert_eq!(frame.spinner, Some("⠋"));
        assert_eq!(frame.elapsed, Some(2));
        assert_eq!(clock.deadline(at(2100), true, focus, true), Some(at(2200)));
    }

    #[test]
    fn reduced_motion_has_only_the_seconds_deadline_and_stopping_clears_it() {
        let start = Instant::now();
        let mut clock = Clock::open(start);
        clock.start(start);
        let later = start + Duration::from_secs(12);
        assert_eq!(
            clock.frame(later, false, None, true),
            MotionFrame {
                elapsed: Some(12),
                ..MotionFrame::default()
            }
        );
        assert_eq!(
            clock.deadline(later, false, None, true),
            Some(later + Duration::from_secs(1))
        );
        assert_eq!(
            clock.frame(later, true, None, false),
            MotionFrame::default()
        );
        assert_eq!(clock.deadline(later, true, None, false), None);
        clock.stop();
        for offset in 0..=10 {
            let now = later + Duration::from_secs(offset);
            assert_eq!(clock.deadline(now, true, Some(start), true), None);
            assert_eq!(clock.frame(now, true, None, false), MotionFrame::default());
        }
        clock.start(later);
        assert_eq!(clock.frame(later, true, None, true).elapsed, Some(0));
        assert_eq!(
            clock.deadline(later, true, Some(start), true),
            Some(later + DELAY)
        );
    }
}
