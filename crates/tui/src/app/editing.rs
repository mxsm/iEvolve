//! Keys that change the draft with the help of a list, and leaving.
use super::{
    App, Sandbox,
    choices::{Picker, moved},
    modes::Next,
};
use crate::{
    command::Intent,
    composer::Editor,
    history::Entry,
    keymap::{self, Action},
    list::{Kind, List, Row, one_row},
};
use crossterm::event::{KeyEvent, KeyEventKind};
use std::time::{Duration, Instant};

/// How long the second press of a key can take.
const WINDOW: Duration = Duration::from_secs(2);

/// A key that needs two presses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Again {
    Interrupt,
    Leave,
    GoBack,
}

impl App {
    /// The list below the draft.
    pub(super) fn list(&self) -> Option<List> {
        let list = |kind, rows: Vec<String>, selected: usize, loading| {
            let rows = rows.into_iter().map(Row::from).collect();
            let mut list = List::new(kind, rows, selected);
            list.loading = loading;
            Some(list)
        };
        let choice = self.choice_list();
        if choice.is_some() {
            return choice;
        }
        if self.prompt.is_some() || self.watch || self.reviewing() {
            return None;
        }
        if let Some(selected) = self.recall.searching() {
            let found = self.recall.matching(&self.input.text);
            let rows = found.iter().map(|entry| one_row(&entry.text)).collect();
            return list(Kind::Earlier, rows, selected, self.recall.loading());
        }
        if let Some((selected, files)) = self.found_files() {
            let rows = files.into_iter().map(str::to_owned).collect();
            return list(Kind::Files, rows, selected, self.files.loading());
        }
        if self.pictures.is_empty() {
            let l = self.options.display.language;
            let running = self.worker.is_some();
            let menu = self.input.menu();
            return menu.map(|menu| List::commands(&menu, running, l));
        }
        None
    }

    /// Files for the reference at the cursor. A name that matches nothing is
    /// ordinary text.
    fn found_files(&self) -> Option<(usize, Vec<&str>)> {
        let selected = self.input.files?;
        let (_, query) = self.input.reference()?;
        let files = self.files.matching(query);
        (!files.is_empty() || self.files.loading()).then_some((selected, files))
    }

    /// Handle a key for an open list, except the list of commands.
    pub(super) fn list_key(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release || self.prompt.is_some() {
            return false;
        }
        self.picker_key(key) || self.search_key(key) || self.file_key(key)
    }

    fn search_key(&mut self, key: KeyEvent) -> bool {
        let Some(selected) = self.recall.searching() else {
            return false;
        };
        let action = match keymap::action(key) {
            // The newest result is on top.
            Some(Action::Search) => Some(Action::Down),
            other => other,
        };
        let count = self.recall.matching(&self.input.text).len();
        if let Some(selected) = moved(action, selected, count) {
            self.recall.select(selected);
            return true;
        }
        match action {
            Some(Action::Escape | Action::Interrupt) => self.recall.cancel_search(&mut self.input),
            Some(Action::Enter | Action::Tab) => self.recall.accept(&mut self.input),
            None | Some(Action::Newline) => {}
            Some(action) => {
                self.input.edit(action);
                self.input.files = None;
                self.recall.select(0);
            }
        }
        true
    }

    fn file_key(&mut self, key: KeyEvent) -> bool {
        let Some((selected, files)) = self.found_files() else {
            return false;
        };
        let action = keymap::action(key);
        if let Some(selected) = moved(action, selected, files.len()) {
            self.input.files = Some(selected);
            return true;
        }
        match action {
            Some(Action::Escape) => self.input.files = None,
            Some(Action::Enter | Action::Tab) => {
                let Some(path) = files.get(selected).map(|path| (*path).to_owned()) else {
                    return false;
                };
                let complete = self.input.reference().is_some_and(|(_, q)| q == path);
                if complete && action == Some(Action::Enter) {
                    self.input.files = None;
                    return false;
                }
                self.input.complete_file(&path);
            }
            _ => return false,
        }
        true
    }

    /// Return true for the second press of a key within a short time.
    pub(super) fn repeated(&mut self, key: Again, now: Instant) -> bool {
        let before = self.again.take();
        if before.is_some_and(|(k, at)| k == key && now.duration_since(at) < WINDOW) {
            return true;
        }
        self.again = Some((key, now));
        false
    }

    /// Forget the first press. Return whether its hint was visible.
    pub(super) fn expire(&mut self, now: Instant) -> bool {
        let old = |(_, at): (Again, Instant)| now.duration_since(at) >= WINDOW;
        let expired = self.again.is_some_and(old);
        if expired {
            self.again = None;
        }
        expired
    }

    pub(super) fn hint(&self) -> Option<&'static str> {
        let l = self.options.display.language;
        if self.again.is_none() && self.sandbox.pending() {
            return Some(match self.sandbox {
                Sandbox::Checking(_, Next::Report) | Sandbox::Inspecting(_) => {
                    l.text("Checking the sandbox…", "正在检查沙箱…")
                }
                _ => l.text(
                    "Checking the sandbox for auto mode…",
                    "正在为 auto 模式检查沙箱…",
                ),
            });
        }
        let busy = self.worker.is_some() && !self.watch;
        if self.again.is_none()
            && busy
            && let Some(worker) = self.worker.as_ref().filter(|w| !w.reviewing())
        {
            use ievolve_runtime::PauseState;
            match worker.control.pause_state() {
                PauseState::Paused(_) => {
                    return Some(l.text(
                        "Paused · F7 resume · Esc stop",
                        "已暂停 · F7 继续 · Esc 停止",
                    ));
                }
                PauseState::Requested => {
                    return Some(l.text(
                        "Pausing after work in progress…",
                        "正在暂停，等待已启动的操作结束…",
                    ));
                }
                _ => {}
            }
        }
        Some(match self.again?.0 {
            Again::Interrupt => l.text("Press Ctrl+C again to exit", "再按一次 Ctrl+C 退出"),
            Again::Leave if busy => l.text(
                "Press Ctrl+D again to stop the task and exit",
                "再按一次 Ctrl+D 停止任务并退出",
            ),
            Again::Leave => l.text("Press Ctrl+D again to exit", "再按一次 Ctrl+D 退出"),
            Again::GoBack => l.text(
                "Press Esc again to undo an earlier message",
                "再按一次 Esc 撤销以前的消息",
            ),
        })
    }

    /// Ctrl+C. Return whether to leave.
    pub(super) fn interrupt(&mut self, now: Instant) -> bool {
        let running = |w: &crate::worker::Worker| !w.control.cancelled();
        if !self.watch && self.worker.as_ref().is_some_and(running) {
            self.again = None;
            if let Err(code) = self.handle(Intent::Stop) {
                self.show_error(&code);
            }
            return false;
        }
        if !self.input.text.is_empty() || !self.pictures.is_empty() {
            self.again = None;
            self.input = Editor::default();
            self.pictures.clear();
            return false;
        }
        self.repeated(Again::Interrupt, now)
    }

    /// Esc on an empty draft. The second press lists the messages.
    pub(super) fn go_back(&mut self, now: Instant) -> Result<(), String> {
        let sent = |entry: &Entry| matches!(entry, Entry::User { .. });
        let Some(id) = self.options.id.clone() else {
            return Ok(());
        };
        if !self.chat.lines.iter().any(sent) || !self.repeated(Again::GoBack, now) {
            return Ok(());
        }
        let mut messages = self
            .client
            .sent_messages(&self.options.project, &id)
            .map_err(|e| e.code)?;
        messages.retain(|message| message.undoable);
        if messages.is_empty() {
            self.chat.push_localized(
                "Notice",
                "No message can be undone. Something else may have changed the files.".into(),
                "没有可以撤销的消息，可能有其他程序改过文件。".into(),
            );
            return Ok(());
        }
        let newest = messages.len() - 1;
        self.picker = Some(Picker::Undo(messages, newest));
        Ok(())
    }

    /// Remember what the user has just sent, in the same form as the session.
    pub(super) fn remember(&mut self, text: String, pasted: bool) {
        if let Ok(text) = self.client.masked_message(&text) {
            self.recall.add(text, pasted);
        }
    }

    pub(super) fn paste(&mut self, text: &str) {
        match &mut self.picker {
            Some(Picker::Shortcuts(_) | Picker::Help(_)) => self.picker = None,
            Some(Picker::Key(key)) => {
                key.add(text);
                return;
            }
            // The rest of the paste can still arrive.
            Some(Picker::Ask(_, _, gate)) => {
                gate.close();
                return;
            }
            Some(_) => return,
            None => {}
        }
        if self.recall.searching().is_some() {
            for c in one_row(text).chars().filter(|c| !c.is_control()) {
                self.input.edit(Action::Type(c));
            }
            self.input.files = None;
            self.recall.select(0);
        } else {
            self.input.paste(text);
        }
    }
}
