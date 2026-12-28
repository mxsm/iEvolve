//! The draft and its command menu.
pub(crate) mod files;
pub(crate) mod layout;
pub(crate) mod recall;
use crate::{
    command::{self, Intent},
    keymap::{self, Action},
};
use crossterm::event::{KeyEvent, KeyEventKind};
use std::cell::Cell;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub(crate) struct Editor {
    pub pasted: bool,
    pub text: String,
    pub cursor: usize,
    selection: Option<usize>,
    /// The selected file while the user completes a reference.
    pub files: Option<usize>,
    /// The width of a row, once the draft was drawn.
    pub columns: Cell<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Menu {
    pub names: Vec<&'static str>,
    pub selected: usize,
}

impl Editor {
    /// Replace the draft, for example with an earlier message.
    pub fn set(&mut self, text: String, pasted: bool) {
        self.cursor = text.len();
        self.pasted = pasted && !text.is_empty();
        self.text = text;
        self.selection = None;
        self.files = None;
    }

    /// Insert text as one piece. It can never submit the draft.
    pub fn paste(&mut self, text: &str) {
        let text = layout::clean(text);
        if text.is_empty() {
            return;
        }
        self.selection = None;
        self.files = None;
        self.pasted = true;
        self.text.insert_str(self.cursor, &text);
        self.cursor += text.len();
    }

    /// Move the cursor by one row. Return false at the first or last row.
    fn vertical(&mut self, down: bool) -> bool {
        let width = match self.columns.get() {
            0 => usize::MAX,
            width => width,
        };
        let rows = layout::rows(&self.text, width);
        let (row, cells) = layout::place(&rows, &self.text, self.cursor);
        let target = if down {
            Some(row + 1)
        } else {
            row.checked_sub(1)
        };
        let Some(target) = target.and_then(|row| rows.get(row)) else {
            return false;
        };
        let mut at = layout::position(target, &self.text, cells);
        // The end of a full row is the start of the next one.
        let wrapped = !self.text[target.end..].starts_with('\n');
        if at == target.end && at > target.start && wrapped && at < self.text.len() {
            at = self.before(at);
        }
        self.cursor = at;
        true
    }

    /// The start of the character that ends at a position. An emoji can have
    /// several parts.
    fn before(&self, at: usize) -> usize {
        let glyph = self.text[..at].graphemes(true).next_back();
        at - glyph.map_or(0, str::len)
    }

    fn after(&self, at: usize) -> usize {
        at + self.text[at..].graphemes(true).next().map_or(0, str::len)
    }

    fn line(&self) -> std::ops::Range<usize> {
        let start = self.text[..self.cursor].rfind('\n').map_or(0, |at| at + 1);
        let end = self.text[self.cursor..].find('\n');
        start..end.map_or(self.text.len(), |at| self.cursor + at)
    }

    fn remove(&mut self, range: std::ops::Range<usize>) {
        self.cursor = range.start;
        self.text.replace_range(range, "");
        if self.text.is_empty() {
            self.pasted = false;
        }
    }

    /// Change the draft or move in it.
    pub fn edit(&mut self, action: Action) {
        use Action::*;
        let (cursor, line) = (self.cursor, self.line());
        match action {
            Type(c) => {
                self.text.insert(cursor, c);
                self.cursor += c.len_utf8();
            }
            Newline => {
                self.text.insert(cursor, '\n');
                self.cursor += 1;
            }
            Left => self.cursor = self.before(cursor),
            Right => self.cursor = self.after(cursor),
            Home => self.cursor = line.start,
            End => self.cursor = line.end,
            Backspace => self.remove(self.before(cursor)..cursor),
            Delete | Leave => self.remove(cursor..self.after(cursor)),
            DeleteWord => {
                let before = self.text[..cursor].trim_end();
                let start = before
                    .char_indices()
                    .rfind(|(_, c)| c.is_whitespace())
                    .map_or(0, |(at, c)| at + c.len_utf8());
                self.remove(start..cursor);
            }
            // At the edge of a line, continue with the next one.
            DeleteToStart if cursor == line.start => self.remove(self.before(cursor)..cursor),
            DeleteToStart => self.remove(line.start..cursor),
            DeleteToEnd if cursor == line.end => self.remove(cursor..self.after(cursor)),
            DeleteToEnd => self.remove(cursor..line.end),
            _ => return,
        }
        if self.files.is_some() || action == Type('@') {
            self.files = self.reference().map(|_| 0);
        }
    }

    pub fn menu(&self) -> Option<Menu> {
        let selected = self.selection?;
        let prefix = self.text.strip_prefix('/')?;
        if self.pasted || prefix.contains(char::is_whitespace) {
            return None;
        }
        let names = command::matching(prefix);
        Some(Menu {
            selected: selected.min(names.len().saturating_sub(1)),
            names,
        })
    }

    // Return false for complete hand-typed commands and unknown names so
    // Enter can submit them through the normal command and skill resolver.
    fn menu_key(&mut self, action: Action, pressed: bool) -> bool {
        use Action::*;
        if !matches!(action, Up | Down | Enter | Tab | Escape) {
            return false;
        }
        let Some(menu) = self.menu() else {
            return false;
        };
        let count = menu.names.len();
        match action {
            Up if count > 0 => self.selection = Some((menu.selected + count - 1) % count),
            Down if count > 0 => self.selection = Some((menu.selected + 1) % count),
            Escape => self.selection = None,
            Enter | Tab if pressed => {
                let Some(&name) = menu.names.get(menu.selected) else {
                    return action == Tab;
                };
                if action == Enter && self.text.strip_prefix('/') == Some(name) {
                    return false;
                }
                self.text = command::completed(name);
                self.cursor = self.text.len();
                self.selection = None;
            }
            _ => {}
        }
        true
    }

    #[cfg(test)]
    fn key(&mut self, key: KeyEvent, running: bool, prompt: bool, watch: bool) -> Intent {
        self.key_with_skills(key, running, prompt, watch, false, |_| false)
    }

    pub fn key_with_skills(
        &mut self,
        key: KeyEvent,
        running: bool,
        prompt: bool,
        watch: bool,
        attached: bool,
        known: impl FnOnce(&str) -> bool,
    ) -> Intent {
        use Action::*;
        if key.kind == KeyEventKind::Release {
            return Intent::None;
        }
        let eligible = !watch && !running && !prompt && !attached && !self.pasted;
        if !eligible {
            self.selection = None;
        }
        let pressed = key.kind == KeyEventKind::Press;
        let Some(action) = keymap::action(key) else {
            return Intent::None;
        };
        match action {
            Interrupt => return Intent::Interrupt,
            Leave if self.text.is_empty() => return Intent::Leave,
            PageUp => return Intent::Scroll(5),
            PageDown => return Intent::Scroll(-5),
            _ if watch => return Intent::None,
            Escape if running => return Intent::Stop,
            _ if eligible && self.menu_key(action, pressed) => return Intent::None,
            PasteImage if !running && !prompt && pressed => return Intent::PasteImage,
            Escape if self.text.is_empty() && !attached && !prompt => {
                return if pressed {
                    Intent::GoBack
                } else {
                    Intent::None
                };
            }
            Escape => {
                *self = Self::default();
                return Intent::ClearDraft;
            }
            Search if !prompt && pressed => return Intent::Search,
            OpenEditor if !prompt && pressed => return Intent::OpenEditor,
            Up if !self.vertical(false) && !prompt => return Intent::Previous,
            Down if !self.vertical(true) && !prompt => return Intent::Next,
            Up | Down => {}
            Original if prompt && pressed => return Intent::ToggleReview,
            Tab if prompt => {}
            Enter | Tab => {
                if !pressed {
                    return Intent::None;
                }
                if prompt {
                    return Intent::Answer(std::mem::take(self).text);
                }
                return self.submit(action, running, attached, eligible, known);
            }
            _ => {
                if eligible && action == Type('/') && self.cursor == 0 {
                    self.selection = Some(0);
                }
                self.edit(action);
                if prompt {
                    self.files = None;
                }
            }
        }
        if self.selection.is_some() {
            self.selection = self.text.starts_with('/').then_some(0);
        }
        Intent::None
    }

    fn submit(
        &mut self,
        action: Action,
        running: bool,
        attached: bool,
        eligible: bool,
        known: impl FnOnce(&str) -> bool,
    ) -> Intent {
        let trimmed = self.text.trim();
        if trimmed.starts_with('/') {
            // These do not disturb a running task. A new mode waits for
            // the next message.
            let waits = running && !attached && !self.pasted && action == Action::Enter;
            let mut intent = match command::parse(trimmed) {
                intent @ (Intent::Mode(_) | Intent::Plan(_) | Intent::Changes)
                    if eligible || waits =>
                {
                    intent
                }
                _ if !eligible || action == Action::Tab => return Intent::Invalid,
                intent => intent,
            };
            if intent == Intent::Invalid
                && let Some(name) = command::name(trimmed)
                && command::find(name).is_none()
                && known(name)
            {
                intent = Intent::Send(trimmed.into());
            }
            if intent != Intent::Invalid {
                *self = Self::default();
            }
            return intent;
        }
        let Editor { text, pasted, .. } = std::mem::take(self);
        if text.trim().is_empty() {
            return Intent::None;
        }
        let intent = if !running {
            Intent::Send(text)
        } else if action == Action::Tab {
            Intent::Queue(text)
        } else {
            Intent::Steer(text)
        };
        if pasted {
            Intent::Outside(Box::new(intent))
        } else {
            intent
        }
    }
}

#[cfg(test)]
mod tests;
