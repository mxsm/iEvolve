//! Decisions that wait for the user, and lists that the user opens.
use super::{App, modes::Next};
use crate::{
    command::Intent,
    composer::Editor,
    decision::{Choice, Decision},
    gate::Gate,
    keyboard::Waiting,
    keymap::{self, Action, SHORTCUTS},
    list::{Kind, List, Row, one_row},
};
use crossterm::event::{KeyEvent, KeyEventKind};
use ievolve_runtime::{
    ApprovalReply, PROFILES, PermissionMode, PlanState, SentMessage, SessionMode, select,
};
use std::{sync::mpsc::Sender, time::Instant};

/// A running task waits for this.
pub(super) struct Prompt {
    /// The draft that the user was writing.
    pub saved: Editor,
    pub gate: Gate,
    pub asked: Asked,
}

pub(super) enum Asked {
    Approval(Box<Decision>, Sender<ApprovalReply>),
    Question(Question, Sender<String>),
}

/// A question from the model. An answer is only text and never a permission.
pub(super) struct Question {
    pub options: Vec<String>,
    pub selected: usize,
    /// The user writes another answer.
    pub writing: bool,
}

impl Question {
    pub fn new(options: Vec<String>) -> Self {
        Self {
            writing: options.is_empty(),
            options,
            selected: 0,
        }
    }
}

impl Prompt {
    pub fn new(asked: Asked, saved: Editor) -> Self {
        Self {
            saved,
            gate: Gate::default(),
            asked,
        }
    }

    pub fn decision(&self) -> Option<&Decision> {
        match &self.asked {
            Asked::Approval(decision, _) => Some(decision),
            Asked::Question(..) => None,
        }
    }
}

/// A list that the user opened, or that a finished plan opens.
pub(super) enum Picker {
    Models(usize),
    /// The model and one of its efforts.
    Efforts(usize, usize),
    Modes(usize),
    Undo(Vec<SentMessage>, usize),
    Plan(usize, Gate),
    /// The first visible shortcut.
    Shortcuts(usize),
}

/// The next entry of a list, or nothing if the key does something else.
pub(crate) fn moved(action: Option<Action>, selected: usize, count: usize) -> Option<usize> {
    let last = count.saturating_sub(1);
    Some(match action? {
        Action::Up => selected.checked_sub(1).unwrap_or(last),
        Action::Down if selected >= last => 0,
        Action::Down => selected + 1,
        _ => return None,
    })
}

impl App {
    /// What protects the open choice from other keys.
    pub(super) fn gate(&self) -> Option<&Gate> {
        match (&self.prompt, &self.picker) {
            (Some(prompt), _) => Some(&prompt.gate),
            (None, Some(Picker::Plan(_, gate))) => Some(gate),
            _ => None,
        }
    }

    pub(super) fn waiting(&self) -> Waiting {
        match (&self.prompt, &self.picker) {
            (Some(prompt), _) => match &prompt.asked {
                Asked::Question(q, _) if q.writing => Waiting::Answer,
                Asked::Approval(decision, _) if decision.explaining => Waiting::Answer,
                _ => Waiting::Choice,
            },
            (None, Some(Picker::Plan(..))) => Waiting::Choice,
            _ => Waiting::Draft,
        }
    }

    /// Discard a key that was not meant for the open choice. Ctrl+C always
    /// stops the task, and a page that is too small has nothing to choose.
    pub(super) fn discards(&self, key: KeyEvent, now: Instant) -> bool {
        let Some(gate) = self.gate() else {
            return false;
        };
        let decision = self.prompt.as_ref().and_then(Prompt::decision);
        key.kind != KeyEventKind::Release
            && decision.is_none_or(|d| d.readable.get())
            && !gate.accepts(now)
            && keymap::action(key) != Some(Action::Interrupt)
    }

    /// Answer the running task. Return false for keys that leave the interface.
    pub(super) fn prompt_key(&mut self, key: KeyEvent) -> Result<bool, String> {
        let Some(prompt) = &mut self.prompt else {
            return Ok(false);
        };
        let action = keymap::action(key);
        let pressed = key.kind == KeyEventKind::Press;
        let scroll = match action {
            Some(Action::Interrupt) => return Ok(false),
            Some(Action::Leave) if self.input.text.is_empty() => return Ok(false),
            Some(Action::PageUp) => 5,
            Some(Action::PageDown) => -5,
            _ => 0,
        };
        if key.kind == KeyEventKind::Release {
            return Ok(true);
        }
        if scroll != 0 {
            match prompt.decision() {
                Some(decision) => decision.scroll(scroll),
                None => self.handle(Intent::Scroll(scroll))?,
            }
            return Ok(true);
        }
        let empty = self.input.text.trim().is_empty();
        match &mut prompt.asked {
            Asked::Approval(decision, _) if decision.explaining => match action {
                Some(Action::Escape) => {
                    decision.explaining = false;
                    self.input = Editor::default();
                }
                Some(Action::Enter) if pressed => {
                    let reason = std::mem::take(&mut self.input).text.trim().to_owned();
                    let reason = (!reason.is_empty()).then_some(reason);
                    self.decide(ApprovalReply::Refuse(reason))?;
                }
                Some(Action::Newline | Action::Enter) | None => {}
                Some(action) => self.input.edit(action),
            },
            Asked::Approval(decision, _) => {
                let count = decision.choices().len();
                if let Some(selected) = moved(action, decision.selected, count) {
                    decision.selected = selected;
                    return Ok(true);
                }
                let choice = match action {
                    Some(Action::Escape) => Some(Choice::Stop),
                    Some(Action::Enter) => decision.choices().get(decision.selected).copied(),
                    Some(Action::Type(c)) => decision.choice(c),
                    Some(Action::Original) if pressed => {
                        decision.toggle();
                        None
                    }
                    Some(Action::Tab) if pressed && decision.readable.get() => {
                        decision.explaining = true;
                        None
                    }
                    _ => None,
                };
                match choice.filter(|_| pressed) {
                    Some(Choice::Once) => self.decide(ApprovalReply::Once)?,
                    Some(Choice::Session) => self.decide(ApprovalReply::Session)?,
                    Some(Choice::Refuse) => self.decide(ApprovalReply::Refuse(None))?,
                    Some(Choice::Stop) => self.handle(Intent::Stop)?,
                    None => {}
                }
            }
            Asked::Question(question, _) if question.writing => match action {
                Some(Action::Escape) if question.options.is_empty() => self.handle(Intent::Stop)?,
                Some(Action::Escape) => {
                    question.writing = false;
                    self.input = Editor::default();
                }
                Some(Action::Enter) if pressed && !empty => {
                    let text = std::mem::take(&mut self.input).text;
                    self.answer(text)?;
                }
                Some(Action::Enter) | None => {}
                Some(action) => self.input.edit(action),
            },
            Asked::Question(question, _) => {
                let count = question.options.len() + 1;
                if let Some(selected) = moved(action, question.selected, count) {
                    question.selected = selected;
                    return Ok(true);
                }
                let picked = match action {
                    Some(Action::Escape) => return self.handle(Intent::Stop).map(|()| true),
                    Some(Action::Enter) => question.selected,
                    Some(Action::Type(c @ '1'..='9')) => c as usize - '1' as usize,
                    Some(action @ Action::Type(_)) => {
                        question.writing = true;
                        self.input.edit(action);
                        return Ok(true);
                    }
                    _ => return Ok(true),
                };
                if !pressed || picked >= count {
                    return Ok(true);
                }
                match question.options.get(picked).cloned() {
                    Some(text) => self.answer(text)?,
                    None => question.writing = true,
                }
            }
        }
        // References belong to a message.
        self.input.files = None;
        Ok(true)
    }

    /// Reply to an approval and return to the draft.
    pub(super) fn decide(&mut self, reply: ApprovalReply) -> Result<(), String> {
        let decision = self.prompt.as_ref().and_then(Prompt::decision);
        // Never allow what the user could not read.
        if decision.is_none_or(|d| reply.allows() && !d.readable.get()) {
            return Ok(());
        }
        if let Some(prompt) = self.prompt.take() {
            self.input = prompt.saved;
            if let Asked::Approval(_, sender) = prompt.asked {
                sender.send(reply).map_err(|_| "prompt_expired")?;
            }
        }
        Ok(())
    }

    fn answer(&mut self, text: String) -> Result<(), String> {
        if let Some(prompt) = self.prompt.take() {
            self.input = prompt.saved;
            if let Asked::Question(_, sender) = prompt.asked {
                sender.send(text).map_err(|_| "prompt_expired")?;
            }
        }
        Ok(())
    }

    /// The list for an open question or picker.
    pub(super) fn choice_list(&self) -> Option<List> {
        let l = self.options.display.language;
        let about = |(text, about): (&str, String)| Row {
            text: text.into(),
            about,
        };
        if let Some(prompt) = &self.prompt {
            let Asked::Question(question, _) = &prompt.asked else {
                return None;
            };
            if question.writing {
                return None;
            }
            let other = l.text("Write another answer", "自己写答案").to_owned();
            let rows = question.options.iter().cloned().chain([other]);
            let rows = rows.map(Row::from).collect();
            let mut list = List::new(Kind::Answers, rows, question.selected);
            list.ready = prompt.gate.is_open();
            return Some(list);
        }
        Some(match self.picker.as_ref()? {
            Picker::Undo(messages, selected) => {
                let rows = messages.iter();
                let rows = rows.map(|m| format!("#{}  {}", m.number, one_row(&m.content.text)));
                List::new(Kind::Undo, rows.map(Row::from).collect(), *selected)
            }
            Picker::Models(selected) => {
                let rows = PROFILES.iter().map(|p| {
                    let mut facts = vec![
                        p.destination.to_string(),
                        format!("{} {}", p.context, l.text("tokens", "词元")),
                    ];
                    if !p.tools {
                        facts.push(l.text("no tools", "不支持工具").into());
                    }
                    if p.images {
                        facts.push(l.text("images", "支持图片").into());
                    }
                    about((p.name, facts.join(" · ")))
                });
                List::new(Kind::Models, rows.collect(), *selected)
            }
            Picker::Efforts(model, selected) => {
                let rows = PROFILES[*model].efforts.iter();
                let rows = rows.map(|effort| Row::from(effort.to_string()));
                List::new(Kind::Efforts, rows.collect(), *selected)
            }
            Picker::Modes(selected) => {
                let rows = SessionMode::ALL.map(|mode| {
                    let text = match mode {
                        SessionMode::Ask => l.text(
                            "Ask before each edit and command",
                            "每次改文件或运行命令前询问",
                        ),
                        SessionMode::Auto => l.text(
                            "Edit files and run sandboxed commands without asking",
                            "直接改文件，在沙箱里直接运行命令",
                        ),
                        SessionMode::Plan => l.text(
                            "Propose a plan without changing files",
                            "只制定计划，不改文件",
                        ),
                        SessionMode::ReadOnly => l.text("Inspect files only", "只读文件"),
                    };
                    about((mode.name(), text.into()))
                });
                List::new(Kind::Modes, rows.into(), *selected)
            }
            Picker::Plan(selected, gate) => {
                let rows = [
                    l.text(
                        "Yes, edit files and run sandboxed commands without asking",
                        "开始，直接改文件并在沙箱里运行命令",
                    ),
                    l.text(
                        "Yes, and ask before each edit and command",
                        "开始，每次改文件或运行命令前询问",
                    ),
                    l.text("No, keep changing the plan", "先不开始，继续修改计划"),
                ];
                let rows = rows.map(|text| Row::from(text.to_owned()));
                let mut list = List::new(Kind::Plan, rows.into(), *selected);
                list.ready = gate.is_open();
                list
            }
            Picker::Shortcuts(first) => {
                let rows = SHORTCUTS
                    .iter()
                    .map(|(key, en, zh)| about((key, l.text(en, zh).into())));
                List::new(Kind::Shortcuts, rows.collect(), *first)
            }
        })
    }

    /// Handle a key for a list that the user opened.
    pub(super) fn picker_key(&mut self, key: KeyEvent) -> bool {
        let Some(picker) = &mut self.picker else {
            return false;
        };
        let action = keymap::action(key);
        let (selected, count) = match picker {
            Picker::Models(selected) => (selected, PROFILES.len()),
            Picker::Efforts(model, selected) => (selected, PROFILES[*model].efforts.len()),
            Picker::Modes(selected) => (selected, SessionMode::ALL.len()),
            Picker::Undo(messages, selected) => (selected, messages.len()),
            Picker::Plan(selected, _) => (selected, 3),
            Picker::Shortcuts(first) => {
                match action {
                    Some(Action::Up) => *first = first.saturating_sub(1),
                    Some(Action::Down) => *first = (*first + 1).min(SHORTCUTS.len() - 1),
                    _ => {
                        self.picker = None;
                        // Other keys keep their meaning.
                        return matches!(
                            action,
                            Some(Action::Escape | Action::Enter | Action::Type('?'))
                        );
                    }
                }
                return true;
            }
        };
        if let Some(next) = moved(action, *selected, count) {
            *selected = next;
            return true;
        }
        let picked = match (action, &*picker) {
            (Some(Action::Enter), _) => *match picker {
                Picker::Models(n)
                | Picker::Efforts(_, n)
                | Picker::Modes(n)
                | Picker::Undo(_, n)
                | Picker::Plan(n, _)
                | Picker::Shortcuts(n) => n,
            },
            (Some(Action::Type(c @ '1'..='3')), Picker::Plan(..)) => c as usize - '1' as usize,
            (Some(Action::Escape | Action::Interrupt | Action::Leave), Picker::Plan(..)) => 2,
            (Some(Action::Escape | Action::Interrupt | Action::Leave), _) => {
                self.picker = None;
                return true;
            }
            _ => return true,
        };
        if key.kind == KeyEventKind::Press
            && let Some(picker) = self.picker.take()
            && let Err(code) = self.pick(picker, picked)
        {
            self.show_error(&code);
        }
        true
    }

    fn pick(&mut self, picker: Picker, n: usize) -> Result<(), String> {
        match picker {
            Picker::Models(_) => {
                let efforts = PROFILES[n].efforts;
                let default = select(PROFILES[n].name, None).map_err(|e| e.code)?;
                if efforts.len() < 2 {
                    return self.change_model(default);
                }
                let current = self.options.selection.as_ref();
                let current = current.filter(|s| s.model == default.model);
                let effort = &current.unwrap_or(&default).effort;
                let known = |name: &&str| **name == *effort;
                let at = efforts.iter().position(|name| known(&&**name));
                self.picker = Some(Picker::Efforts(n, at.unwrap_or_default()));
            }
            Picker::Efforts(model, _) => {
                let model = &PROFILES[model];
                let selection =
                    select(model.name, model.efforts.get(n).copied()).map_err(|e| e.code)?;
                self.change_model(selection)?;
            }
            Picker::Modes(_) => self.change_mode(SessionMode::ALL.get(n).copied()),
            Picker::Undo(mut messages, _) if n < messages.len() => {
                let message = messages.swap_remove(n);
                self.handle(Intent::Undo(message.number))?;
                // The user can now send it in another form.
                let text = crate::composer::layout::clean(&message.content.text);
                self.input.set(text, message.content.pasted);
            }
            Picker::Plan(..) => match n {
                0 => self.automatic(Next::Plan),
                1 => self.start_plan(PermissionMode::Ask)?,
                _ => self.chat.push_localized(
                    "Plan",
                    "Send a message to change the plan, or use /plan approve to start.".into(),
                    "发送消息继续修改计划，或用 /plan approve 开始执行。".into(),
                ),
            },
            Picker::Undo(..) | Picker::Shortcuts(_) => {}
        }
        Ok(())
    }

    pub(super) fn open_models(&mut self) {
        let current = self.options.selection.as_ref();
        let at = PROFILES
            .iter()
            .position(|p| current.is_some_and(|s| s.model == p.name));
        self.picker = Some(Picker::Models(at.unwrap_or_default()));
    }

    pub(super) fn open_modes(&mut self) {
        let mode = self.options.launch.session_mode();
        let at = SessionMode::ALL.iter().position(|m| *m == mode);
        self.picker = Some(Picker::Modes(at.unwrap_or_default()));
    }

    /// Ask what to do with a finished plan. The user has just seen it.
    pub(super) fn offer_plan(&mut self) {
        let asks = self.options.launch.mode != PermissionMode::Auto;
        self.picker = Some(Picker::Plan(usize::from(asks), Gate::default()));
    }

    pub(super) fn start_plan(&mut self, mode: PermissionMode) -> Result<(), String> {
        let PlanState::Proposed(plan) = &self.plan else {
            return Err("no_pending_plan".into());
        };
        let plan = plan.clone();
        self.options.launch.mode = mode;
        self.begin(super::START_PLAN.into(), false, Some(plan))
    }
}
