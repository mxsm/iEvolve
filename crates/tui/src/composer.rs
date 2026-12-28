//! The draft and its command menu.
use crate::{
    command::{self, Intent},
    keymap::{self, Action},
};
use crossterm::event::{KeyEvent, KeyEventKind};

#[derive(Default)]
pub(crate) struct Editor {
    pub pasted: bool,
    pub text: String,
    pub cursor: usize,
    selection: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Menu {
    pub names: Vec<&'static str>,
    pub selected: usize,
}

impl Editor {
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
            Quit => return Intent::Quit,
            PageUp => return Intent::Scroll(5),
            PageDown => return Intent::Scroll(-5),
            _ if watch => return Intent::None,
            Escape if running => return Intent::Stop,
            _ if eligible && self.menu_key(action, pressed) => return Intent::None,
            PasteImage if !running && !prompt && pressed => return Intent::PasteImage,
            Escape => {
                *self = Self::default();
                return Intent::ClearDraft;
            }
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
            Type(c) => {
                if eligible && c == '/' && self.cursor == 0 {
                    self.selection = Some(0);
                }
                self.text.insert(self.cursor, c);
                self.cursor += c.len_utf8();
            }
            Left | Backspace if self.cursor > 0 => {
                let at = self.text.floor_char_boundary(self.cursor - 1);
                if action == Backspace {
                    self.text.remove(at);
                }
                self.cursor = at;
            }
            Right if self.cursor < self.text.len() => {
                self.cursor = self.text.ceil_char_boundary(self.cursor + 1)
            }
            Delete if self.cursor < self.text.len() => {
                self.text.remove(self.cursor);
            }
            Home => self.cursor = 0,
            End => self.cursor = self.text.len(),
            _ => {}
        }
        if self.selection.is_some() && matches!(action, Type(_) | Backspace | Delete) {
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
