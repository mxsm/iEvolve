//! Decisions that wait for the user, and lists that the user opens.
use super::{
    App,
    setup::{Check, Key},
};
use crate::{
    Language,
    command::{self, Intent},
    composer::Editor,
    decision::{Choice, Decision},
    gate::Gate,
    keyboard::Waiting,
    keymap::{self, Action, SHORTCUTS},
    list::{Kind, List, Row, one_row},
};
use crossterm::event::{KeyEvent, KeyEventKind};
use ievolve_runtime::{
    Allowed, ApprovalReply, PROFILES, PermissionMode, PlanState, SentMessage, SessionMode, mcp,
    select,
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
    /// The modes, and then what the user allowed for this session.
    Modes(usize),
    Undo(Vec<SentMessage>, usize),
    Servers(Vec<mcp::ServerStatus>, usize),
    /// A decision with a selected answer.
    Ask(Ask, usize, Gate),
    /// The first visible shortcut.
    Shortcuts(usize),
    /// The first visible row of the commands and shortcuts.
    Help(usize),
    Key(Key),
    Checking(Check),
}

/// A decision that lets something happen. The last answer always declines.
pub(super) enum Ask {
    Plan,
    Provider {
        /// A key is already in the credential store.
        saved: bool,
    },
    Access,
    Server(Box<mcp::Plan>),
    /// The name of a server.
    StopServer(String),
    SignOut,
}

impl Ask {
    fn title(&self, l: Language) -> &'static str {
        match self {
            Self::Plan => l.text("Start work on this plan?", "按这份计划开始执行吗？"),
            Self::Provider { .. } => l.text("Which model should answer?", "用哪个模型回答？"),
            Self::Access => l.text(
                "Allow OpenAI for this project? The text above says what is sent.",
                "允许本项目使用 OpenAI 吗？上面列出了会发送的内容。",
            ),
            Self::Server(_) => l.text(
                "Allow this MCP server? The text above says what it can do.",
                "允许这个 MCP 服务吗？上面列出了它能做的事。",
            ),
            Self::StopServer(_) => l.text(
                "This MCP server is allowed for this project",
                "本项目已允许这个 MCP 服务",
            ),
            Self::SignOut => l.text(
                "Remove the OpenAI key from the system credential store?",
                "从系统凭据库中删除 OpenAI 密钥吗？",
            ),
        }
    }

    fn answers(&self, l: Language) -> Vec<&'static str> {
        let local = l.text(
            "Use qwen3:1.7b on this computer through Ollama, also for new sessions",
            "用 Ollama 在本机运行 qwen3:1.7b，以后的新会话也用它",
        );
        match self {
            Self::Plan => vec![
                l.text(
                    "Yes, edit files and run local commands with your file and network access without asking",
                    "开始，直接改文件并在本机运行命令，可访问文件和网络",
                ),
                l.text(
                    "Yes, and ask before each edit and command",
                    "开始，每次改文件或运行命令前询问",
                ),
                l.text("No, keep changing the plan", "先不开始，继续修改计划"),
            ],
            Self::Provider { saved } => {
                let mut answers = vec![
                    l.text("Use OpenAI with an API key", "使用 OpenAI，需要 API 密钥"),
                    local,
                    l.text("Not now", "暂不设置"),
                ];
                if *saved {
                    answers[0] = l.text("Replace the OpenAI API key", "更换 OpenAI API 密钥");
                    let first =
                        l.text("Use OpenAI with the saved key", "用已保存的密钥使用 OpenAI");
                    answers.insert(0, first);
                }
                answers
            }
            Self::Access => vec![
                l.text("Yes, allow it for this project", "允许，仅限本项目"),
                local,
                l.text("No, send nothing", "不允许，什么都不发送"),
            ],
            Self::Server(_) => vec![
                l.text("Yes, allow it for this project", "允许，仅限本项目"),
                l.text("No", "不允许"),
            ],
            Self::StopServer(_) => vec![
                l.text("Stop allowing it", "不再允许"),
                l.text("Keep it", "保持不变"),
            ],
            Self::SignOut => vec![
                l.text("Yes, for every project", "删除，对所有项目生效"),
                l.text("No, keep it", "保留"),
            ],
        }
    }
}

impl Picker {
    /// Enter alone never allows, sends or removes anything.
    pub fn ask(ask: Ask) -> Self {
        let selected = match ask {
            Ask::Provider { .. } => 0,
            _ => ask.answers(Language::English).len() - 1,
        };
        Self::Ask(ask, selected, Gate::default())
    }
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
            (None, Some(Picker::Ask(_, _, gate))) => Some(gate),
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
            (None, Some(Picker::Ask(..))) => Waiting::Choice,
            (None, Some(Picker::Key(_))) => Waiting::Answer,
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

    /// Pasted text can become a reason or a written answer. Only Enter sends it.
    pub(super) fn paste_words(&mut self, text: &str) {
        if self.prompt.is_some() && self.waiting() == Waiting::Answer {
            self.input.paste(text.trim_end());
        }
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
                        p.destination().to_string(),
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
                            "Edit files and run local commands with your file and network access without asking",
                            "直接改文件，直接在本机运行命令，可访问文件和网络",
                        ),
                        SessionMode::Plan => l.text(
                            "Plan without publishing staged edits",
                            "制定计划，不应用副本中的改动",
                        ),
                        SessionMode::ReadOnly => l.text("Inspect files only", "只读文件"),
                    };
                    about((mode.name(), text.into()))
                });
                let ask_again = l.text("ask again", "重新询问");
                let allowed = self.approvals.list().into_iter().map(|item| {
                    let (kind, name) = match &item {
                        Allowed::Command(command) => (l.text("before", "命令"), command),
                        Allowed::File(path) => (l.text("before edits of", "修改文件"), path),
                    };
                    about((ask_again, format!("{kind} {}", one_row(name))))
                });
                let rows = rows.into_iter().chain(allowed).collect();
                List::new(Kind::Modes, rows, *selected)
            }
            Picker::Servers(servers, selected) => {
                let rows = servers.iter();
                let rows = rows.map(|server| about((server.name.as_str(), server.detail.clone())));
                List::new(Kind::Servers, rows.collect(), *selected)
            }
            Picker::Ask(ask, selected, gate) => {
                let rows = ask.answers(l).into_iter();
                let rows = rows.map(|text| Row::from(text.to_owned())).collect();
                let mut list = List::new(Kind::Ask(ask.title(l)), rows, *selected);
                list.ready = gate.is_open();
                list
            }
            Picker::Key(_) => {
                let title = l.text(
                    "Paste your OpenAI API key and press Enter",
                    "粘贴 OpenAI API 密钥，然后按 Enter",
                );
                let rows = [
                    l.text(
                        "It stays hidden and is never part of a session.",
                        "密钥不会显示，也不会写进会话。",
                    ),
                    l.text(
                        "OpenAI checks it once. Then it is saved in the system credential store.",
                        "OpenAI 会验证一次，通过后保存到系统凭据库。",
                    ),
                ];
                let rows = rows.map(|text| Row::from(text.to_owned()));
                List::new(Kind::Key(title), rows.into(), 0)
            }
            Picker::Checking(_) => {
                let title = l.text("Checking the key with OpenAI…", "正在向 OpenAI 验证密钥…");
                List::new(Kind::Key(title), vec![], 0)
            }
            Picker::Help(first) => {
                let commands = command::available().map(|command| {
                    let names = [Some(command.name), command.alias];
                    let names = names.into_iter().flatten().map(|name| format!("/{name}"));
                    let mut text = l.text(command.about.0, command.about.1).to_owned();
                    let rule = command.running.about(l);
                    if !rule.is_empty() {
                        let during = l.text("while a task runs:", "任务运行时：");
                        text = format!("{text} · {during} {rule}");
                    }
                    about((&names.collect::<Vec<_>>().join(" "), text))
                });
                let keys = SHORTCUTS.iter();
                let keys = keys.map(|(key, en, zh)| about((key, l.text(en, zh).into())));
                List::new(Kind::Help, commands.chain(keys).collect(), *first)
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
        let action = keymap::action(key);
        let pressed = key.kind == KeyEventKind::Press;
        let allowed = self.approvals.list().len();
        let Some(picker) = &mut self.picker else {
            return false;
        };
        let (selected, count) = match picker {
            Picker::Models(selected) => (selected, PROFILES.len()),
            Picker::Efforts(model, selected) => (selected, PROFILES[*model].efforts.len()),
            Picker::Modes(selected) => (selected, SessionMode::ALL.len() + allowed),
            Picker::Undo(messages, selected) => (selected, messages.len()),
            Picker::Servers(servers, selected) => (selected, servers.len()),
            Picker::Ask(ask, selected, _) => (selected, ask.answers(Language::English).len()),
            Picker::Key(_) => {
                self.secret_key(action, pressed);
                return true;
            }
            Picker::Checking(_) => {
                if matches!(
                    action,
                    Some(Action::Escape | Action::Interrupt | Action::Leave)
                ) {
                    self.leave_setup();
                }
                return true;
            }
            Picker::Shortcuts(first) | Picker::Help(first) => {
                match action {
                    Some(Action::Up) => *first = first.saturating_sub(1),
                    // Drawing stops at the last row.
                    Some(Action::Down) => *first += 1,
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
        let leaves = matches!(
            action,
            Some(Action::Escape | Action::Interrupt | Action::Leave)
        );
        let selected = *selected;
        let picked = match (action, &*picker) {
            // The text that belongs to the choice can be above the screen.
            (Some(Action::PageUp | Action::PageDown), _) => return false,
            (Some(Action::Enter), _) => selected,
            (Some(Action::Type(c @ '1'..='9')), Picker::Ask(..))
                if (c as usize - '1' as usize) < count =>
            {
                c as usize - '1' as usize
            }
            (_, Picker::Ask(..)) if leaves => count - 1,
            _ if leaves => {
                self.picker = None;
                return true;
            }
            _ => return true,
        };
        if pressed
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
            Picker::Modes(_) => match SessionMode::ALL.get(n) {
                Some(mode) => self.change_mode(Some(*mode)),
                None => {
                    if let Some(item) = self.approvals.list().get(n - SessionMode::ALL.len()) {
                        self.revoke(item);
                    }
                }
            },
            Picker::Servers(..) if self.worker.is_some() => return Err("task_running".into()),
            Picker::Servers(mut servers, _) if n < servers.len() => {
                let server = servers.swap_remove(n);
                match server.state {
                    mcp::ServerState::Approved => {
                        self.picker = Some(Picker::ask(Ask::StopServer(server.name)));
                    }
                    mcp::ServerState::Waiting => {
                        let project = &self.options.project;
                        let plan = self.client.mcp_plan(project, &server.name, &[]);
                        let plan = plan.map_err(|e| e.code)?;
                        self.chat.push(format!("MCP  {}", plan.notice()));
                        self.picker = Some(Picker::ask(Ask::Server(Box::new(plan))));
                    }
                    mcp::ServerState::Unusable => {
                        self.chat
                            .push(format!("MCP  {}: {}", server.name, server.detail));
                    }
                }
            }
            Picker::Undo(mut messages, _) if n < messages.len() => {
                let message = messages.swap_remove(n);
                self.handle(Intent::Undo(message.number))?;
                // The user can now send it in another form.
                let text = crate::composer::layout::clean(&message.content.text);
                self.input.set(text, message.content.pasted);
            }
            Picker::Ask(ask, ..) => return self.answer_ask(ask, n),
            _ => {}
        }
        Ok(())
    }

    fn answer_ask(&mut self, ask: Ask, n: usize) -> Result<(), String> {
        let project = &self.options.project;
        match (ask, n) {
            (Ask::Plan, 0) => self.start_plan(PermissionMode::Auto)?,
            (Ask::Plan, 1) => self.start_plan(PermissionMode::Ask)?,
            (Ask::Plan, _) => self.chat.push_localized(
                "Plan",
                "Send a message to change the plan, or use /plan approve to start.".into(),
                "发送消息继续修改计划，或用 /plan approve 开始执行。".into(),
            ),
            (Ask::Provider { saved }, n) => self.picked_provider(saved, n)?,
            (Ask::Access, n) => self.picked_access(n)?,
            (Ask::Server(plan), 0) => {
                self.client
                    .mcp_approve(project, &plan)
                    .map_err(|e| e.code)?;
                self.show_servers();
            }
            (Ask::StopServer(name), 0) => {
                self.client.mcp_revoke(project, &name).map_err(|e| e.code)?;
                self.show_servers();
            }
            (Ask::SignOut, 0) => self.remove_key()?,
            (Ask::Server(_) | Ask::StopServer(_) | Ask::SignOut, _) => {}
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
        self.picker = Some(Picker::Ask(Ask::Plan, usize::from(asks), Gate::default()));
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
