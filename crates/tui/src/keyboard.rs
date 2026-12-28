//! Reads the keyboard and recognizes pasted text.
//!
//! Most terminals mark a paste. Windows consoles and a few others send one key
//! after the other instead, so that a line break looks like Enter.
use crate::keymap::{self, Action};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use std::{collections::VecDeque, io, time::Duration};

/// How long a paste can pause between two keys.
const PAUSE: Duration = Duration::from_millis(20);

/// What waits for the next key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Waiting {
    Draft,
    /// The answer to a question from the model.
    Answer,
    /// One key decides, so that every group of keys counts as a paste.
    Choice,
}

#[derive(Default)]
pub(crate) struct Keyboard {
    pending: VecDeque<Event>,
}

impl Keyboard {
    pub fn poll(&self, wait: Duration) -> io::Result<bool> {
        if self.pending.is_empty() {
            event::poll(wait)
        } else {
            Ok(true)
        }
    }

    /// Read the next event. A paste must never answer a question.
    pub fn read(&mut self, waiting: Waiting) -> io::Result<Event> {
        if let Some(event) = self.pending.pop_front() {
            return Ok(event);
        }
        let first = event::read()?;
        let Some(c) = character(&first) else {
            return Ok(first);
        };
        let mut text = String::from(c);
        let mut keys = VecDeque::from([first]);
        let mut last = None;
        while event::poll(if keys.len() < 3 && waiting != Waiting::Choice {
            Duration::ZERO
        } else {
            PAUSE
        })? {
            let next = event::read()?;
            if matches!(&next, Event::Key(key) if key.kind == KeyEventKind::Release) {
                continue;
            }
            let Some(c) = character(&next) else {
                last = Some(next);
                break;
            };
            text.push(c);
            keys.push_back(next);
        }
        let event = match pasted(&text, waiting, cfg!(windows)) {
            Some(text) => Event::Paste(text),
            None => {
                let first = keys.pop_front();
                self.pending = keys;
                first.unwrap_or(Event::FocusGained)
            }
        };
        self.pending.extend(last);
        Ok(event)
    }
}

/// What a key adds to a paste.
fn character(event: &Event) -> Option<char> {
    let Event::Key(key) = event else {
        return None;
    };
    if key.kind == KeyEventKind::Release {
        return None;
    }
    match (key.code, key.modifiers) {
        (KeyCode::Enter, KeyModifiers::NONE) => Some('\r'),
        (KeyCode::Char('j'), KeyModifiers::CONTROL) => Some('\n'),
        (KeyCode::Tab, KeyModifiers::NONE) => Some('\t'),
        // The console can pass the marks of a paste on as single keys.
        (KeyCode::Esc, KeyModifiers::NONE) if cfg!(windows) => Some('\u{1b}'),
        _ => match keymap::action(*key) {
            Some(Action::Type(c)) => Some(c),
            _ => None,
        },
    }
}

/// Decide whether keys that arrived together are a paste. People leave more
/// time between two keys than the interface needs to read them. If it was busy
/// for longer, the text only waits in the draft for another Enter. An input
/// method also sends a whole phrase at once, so text on its own counts as typed.
fn pasted(text: &str, waiting: Waiting, windows: bool) -> Option<String> {
    const MARKS: [&str; 2] = ["\u{1b}[200~", "\u{1b}[201~"];
    if text.contains('\u{1b}') {
        return text
            .contains(MARKS[0])
            .then(|| text.replace(MARKS[0], "").replace(MARKS[1], ""));
    }
    if waiting == Waiting::Choice {
        return (text.chars().count() > 1).then(|| text.to_owned());
    }
    // Somebody can hold Enter or Tab.
    if !text.contains(|c: char| !c.is_control()) {
        return None;
    }
    let breaks = |c| matches!(c, '\r' | '\n');
    let ends = text.ends_with(breaks);
    let paste = text.trim_end_matches(breaks).contains(breaks)
        || (waiting == Waiting::Answer && ends)
        || (windows && (ends || (text.starts_with('/') && text.chars().count() >= 3)));
    paste.then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{Waiting::*, pasted};

    #[test]
    fn a_paste_without_marks_never_presses_enter() {
        for windows in [false, true] {
            for text in ["a\rb", "one\r\ntwo\r", "\rlast"] {
                assert_eq!(pasted(text, Draft, windows).as_deref(), Some(text));
            }
            for text in ["yes\r", "y\r", "1\n"] {
                assert_eq!(pasted(text, Answer, windows).as_deref(), Some(text));
            }
            for text in ["yy", "1\r", "\r\r", "\r\n", "yes, please"] {
                assert_eq!(pasted(text, Choice, windows).as_deref(), Some(text));
            }
            for text in ["y", "\r", "\u{1b}"] {
                assert_eq!(pasted(text, Choice, windows), None, "{text:?}");
            }
            for text in ["a", "\r", "\r\r\r", "\t\t\t", "修复空购物车", "\u{1b}x"] {
                assert_eq!(pasted(text, Draft, windows), None, "{text:?}");
            }
        }
        // Scripts outside Windows type a message and Enter in one go.
        assert_eq!(pasted("fix it\r", Draft, false), None);
        assert_eq!(pasted("fix it\r", Draft, true).as_deref(), Some("fix it\r"));
        assert_eq!(pasted("/memory", Draft, true).as_deref(), Some("/memory"));
        let marked = "\u{1b}[200~a\rb\u{1b}[201~";
        assert_eq!(pasted(marked, Draft, true).as_deref(), Some("a\rb"));
    }
}
