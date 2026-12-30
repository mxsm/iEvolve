//! The state of the interface and how work changes it.
mod actions;
pub(crate) mod choices;
mod editing;
mod events;
mod modes;
mod sandbox;
mod session;
mod setup;
use crate::{
    Options, Screen, Status, command,
    composer::{Editor, files::Files, recall::Recall},
    display,
    history::{Entry, Transcript},
    keymap::{self, Action},
    motion, view,
    worker::{Notice, Run, Worker},
};
use choices::{Asked, Picker, Prompt, Question};
use crossterm::event;
use ievolve_core::AgentEvent;
use ievolve_runtime::{
    CloudAccess, Fault, Picture, PlanState, Selection, SessionApprovals, SessionMode, Submission,
};
use std::{
    collections::VecDeque,
    sync::mpsc::{Receiver, TryRecvError},
    time::Instant,
};

/// Automatic mode needs a working sandbox. A check takes about a second, so it
/// runs beside the interface.
#[derive(Default)]
enum Sandbox {
    #[default]
    Unknown,
    Checking(Receiver<Option<Fault>>, modes::Next),
    Inspecting(Receiver<ievolve_runtime::SandboxStatus>),
    Ready,
    /// The conversation says why.
    Broken,
}

/// Sent when the user accepts a plan. The plan itself is already in the session.
pub(crate) const START_PLAN: &str = "Start work on the approved plan.";

/// Whether the interface wrote this message instead of the user.
pub(crate) fn internal(text: &str) -> bool {
    text == START_PLAN || text == session::WRITE_INSTRUCTIONS
}

pub(crate) struct App {
    clock: motion::Clock,
    focus: Option<Instant>,
    phase: ievolve_runtime::Phase,
    last_delta: Option<Instant>,
    pictures: Vec<Picture>,
    /// The mode of the running message. The next one uses the launch options.
    turn: Option<SessionMode>,
    plan: PlanState,
    approvals: SessionApprovals,
    sandbox: Sandbox,
    options: Options,
    client: CloudAccess,
    watch: bool,
    worker: Option<Worker>,
    chat: Transcript,
    input: Editor,
    prompt: Option<Prompt>,
    queue: VecDeque<Submission>,
    deletion: Option<ievolve_runtime::Deletion>,
    scroll: usize,
    page: Option<Page>,
    recall: Recall,
    files: Files,
    picker: Option<Picker>,
    /// Work on an accepted plan is starting.
    starting: bool,
    /// The running task is a command that the user typed.
    direct: bool,
    again: Option<(editing::Again, Instant)>,
    /// A message that waits until the user has finished setup.
    held: Option<Submission>,
    signing_in: bool,
    /// The user chose OpenAI while a local model is selected.
    wants_cloud: bool,
    /// The event loop does this next.
    request: Option<session::Request>,
    clipboard: Option<arboard::Clipboard>,
}

/// What covers the conversation until the user closes it.
enum Page {
    /// Every item with all details.
    Transcript,
    Changes(crate::changes::Changes),
}

impl App {
    /// Open a session for someone at the terminal.
    pub(crate) fn launch(client: CloudAccess, mut options: Options) -> Result<Self, String> {
        // A message can go out as soon as the interface opens. Check first.
        let fault = (options.launch.session_mode() == SessionMode::Auto)
            .then(ievolve_runtime::sandbox_fault);
        if let Some(Some(_)) = fault {
            options.launch.choose(SessionMode::Ask);
        }
        let mut app = Self::open(client, options)?;
        match fault {
            Some(Some(fault)) => app.auto_unavailable(fault),
            Some(None) => app.sandbox = Sandbox::Ready,
            None => {}
        }
        // Register at the interactive entry point, outside worker and replay paths.
        let _ = app.client.remember_project(&app.options.project);
        if !app.watch {
            app.recall
                .load(app.client.clone(), app.options.project.clone());
        }
        Ok(app)
    }

    fn open(client: CloudAccess, mut options: Options) -> Result<Self, String> {
        let pictures = std::mem::take(&mut options.pictures);
        let mut app = Self {
            clock: motion::Clock::default(),
            focus: None,
            phase: ievolve_runtime::Phase::Working,
            last_delta: None,
            pictures,
            turn: None,
            plan: PlanState::None,
            approvals: SessionApprovals::default(),
            sandbox: Sandbox::Unknown,
            client,
            options,
            watch: false,
            worker: None,
            chat: Default::default(),
            input: Default::default(),
            prompt: None,
            queue: Default::default(),
            deletion: None,
            scroll: 0,
            page: None,
            recall: Recall::default(),
            files: Files::default(),
            picker: None,
            starting: false,
            direct: false,
            again: None,
            held: None,
            signing_in: false,
            wants_cloud: false,
            request: None,
            clipboard: None,
        };
        if let Some(id) = app.options.id.as_deref() {
            let project = &app.options.project;
            match app.client.claim(project, Some(id)) {
                Ok((owner, _)) => app.client = owner,
                Err(e) if e.code == "session_busy" => app.watch = true,
                Err(e) => return Err(e.code),
            }
            let mut after = 0;
            // Without the text, the messages still have their numbers.
            let sent = app.client.sent_messages(project, id).unwrap_or_default();
            let mut sent = sent.into_iter().peekable();
            for update in app.client.events(project, id, 0).map_err(|e| e.code)? {
                after = update.sequence;
                if let Some(message) = sent.next_if(|m| m.sequence == after)
                    && !message.content.text.is_empty()
                {
                    app.chat.pending_goal = Some(session::shown(&message.content.text).into());
                }
                app.chat.apply_shared(update.event);
            }
            if app.watch {
                if app.options.selection.is_some()
                    || app.options.prompt.is_some()
                    || !app.pictures.is_empty()
                {
                    return Err("session_busy".into());
                }
                app.worker = Some(Worker::watch(app.client.follow(project, id, after)));
            } else {
                app.queue = app.client.pending(project, id).map_err(|e| e.code)?.into();
                if !app.queue.is_empty() {
                    app.chat.push_localized("Queued",
                        "Saved messages are waiting. With an empty draft, press Tab to send or Esc to discard.".into(),
                        "有已保存的排队消息。输入框为空时按 Tab 发送，按 Esc 取消。".into());
                }
            }
            match app.options.selection.take() {
                Some(selection) => app.change_model(selection)?,
                None => app.refresh_model()?,
            }
            if !app.watch {
                app.resume_plan()?;
            }
        } else {
            let selection = app.options.selection.get_or_insert_default();
            app.client = app.client.with_model(selection.clone());
        }
        if !app.pictures.is_empty() {
            app.images_supported()?;
        }
        Ok(app)
    }

    fn refresh_model(&mut self) -> Result<(), String> {
        let id = self.options.id.as_deref().ok_or("session_missing")?;
        let selection = self
            .client
            .session_model(&self.options.project, id)
            .map_err(|e| e.code)?;
        if !self.watch {
            self.client = self.client.clone().with_model(selection.clone());
        }
        self.options.selection = Some(selection);
        Ok(())
    }

    fn change_model(&mut self, selection: Selection) -> Result<(), String> {
        if self.watch || self.worker.is_some() {
            return Err("session_busy".into());
        }
        let summary = self
            .client
            .switch_model(
                &self.options.project,
                self.options.id.as_deref(),
                selection.clone(),
                self.options.launch.mode,
            )
            .map_err(|e| e.code)?;
        self.options.selection = Some(selection);
        if let Some(summary) = summary {
            self.chat.apply(AgentEvent::Compacted { summary });
        }
        Ok(())
    }

    fn save_queue(&self) -> Result<(), String> {
        if let Some(id) = self.options.id.as_deref()
            && !self.watch
        {
            let pending = Vec::from(self.queue.clone());
            self.client
                .replace_pending(&self.options.project, id, &pending)
                .map_err(|e| e.code)?;
        }
        Ok(())
    }

    fn restored_queue_key(&mut self, key: event::KeyEvent) -> Result<bool, String> {
        if self.watch
            || self.worker.is_some()
            || self.prompt.is_some()
            || !self.pictures.is_empty()
            || self.queue.is_empty()
            || !self.input.text.is_empty()
            || self.recall.searching().is_some()
            || key.kind != event::KeyEventKind::Press
            || !key.modifiers.is_empty()
        {
            return Ok(false);
        }
        let old = self.queue.clone();
        let next = match keymap::action(key) {
            Some(Action::Escape) => {
                self.queue.clear();
                None
            }
            Some(Action::Tab) => self.queue.pop_front(),
            _ => return Ok(false),
        };
        if let Err(error) = self.save_queue() {
            self.queue = old;
            return Err(error);
        }
        if let Some(entry) = next
            && let Err(error) = self.send(entry.text, entry.pasted)
        {
            self.queue = old;
            self.save_queue()?;
            return Err(error);
        }
        Ok(true)
    }

    fn detailed(&self) -> bool {
        matches!(self.page, Some(Page::Transcript))
    }

    pub(crate) fn screen_choice(&self) -> Screen {
        self.options.display.screen
    }

    /// How to return to this conversation, once it has a message.
    pub(crate) fn farewell(&self) -> Option<String> {
        let used = |entry: &Entry| matches!(entry, Entry::User { .. });
        let id = self.options.id.as_deref()?;
        if self.watch || !self.chat.lines.iter().any(used) {
            return None;
        }
        let l = self.options.display.language;
        let label = l.text("To continue:", "继续此会话：");
        Some(format!("{label} ievolve resume {}", crate::text::safe(id)))
    }

    pub(crate) fn explain_full_screen(&mut self) {
        self.chat.push_localized(
            "Notice",
            "This terminal cannot keep the conversation in its history. Using full screen.".into(),
            "此终端无法把对话保留在滚动历史中，已改用全屏。".into(),
        );
    }

    /// Submit the prompt from the command line as if the user had typed it.
    pub(crate) fn submit_prompt(&mut self) {
        let Some(text) = self.options.prompt.take() else {
            return;
        };
        self.clock.skip_intro();
        self.input = Editor::default();
        self.input.cursor = text.len();
        self.input.text = text;
        let intent = self.input.key_with_skills(
            event::KeyEvent::from(event::KeyCode::Enter),
            false,
            false,
            false,
            |name| self.client.is_skill(&self.options.project, name),
        );
        if let Err(code) = self.handle(intent) {
            self.show_error(&code);
        }
    }

    fn send(&mut self, goal: String, pasted: bool) -> Result<(), String> {
        if self.hold(&goal, pasted) {
            return Ok(());
        }
        self.begin(goal, pasted, None)
    }

    fn begin(&mut self, goal: String, pasted: bool, plan: Option<String>) -> Result<(), String> {
        let project = self.options.project.clone();
        let mut launch = self.options.launch.clone();
        let mut approvals = self.approvals.clone();
        let command = command::typed(&goal, pasted).map(str::to_owned);
        if goal == session::WRITE_INSTRUCTIONS {
            self.can_write_instructions()?;
            // Show every change, also in automatic mode and in a file whose
            // edits the user has allowed before.
            launch.choose(SessionMode::Ask);
            approvals = SessionApprovals::default();
        }
        if self.options.id.is_none() {
            let (owner, id) = self.client.claim(&project, None).map_err(|e| e.code)?;
            self.client = owner;
            self.options.id = Some(id);
        }
        let id = self.options.id.clone().ok_or("session_missing")?;
        if plan.is_none() && self.options.launch.plan.is_none() && self.plan != PlanState::None {
            self.client.leave_plan(&project, &id).map_err(|e| e.code)?;
            self.plan = PlanState::None;
        }
        self.turn = Some(if plan.is_some() {
            launch.mode.into()
        } else {
            launch.session_mode()
        });
        self.chat.pending_goal = Some(session::shown(&goal).into());
        self.phase = ievolve_runtime::Phase::Working;
        self.last_delta = None;
        self.clock.start(Instant::now());
        self.focus = None;
        self.picker = None;
        self.starting = plan.is_some();
        self.direct = command.is_some();
        self.worker = Some(Worker::start(Run {
            pasted,
            pictures: std::mem::take(&mut self.pictures),
            client: self.client.clone(),
            project,
            id,
            launch,
            plan,
            command,
            approvals,
            goal,
            record: self.options.record.take(),
        }));
        if self.starting {
            // The next message is ordinary work.
            self.options.launch.plan = None;
        }
        Ok(())
    }

    fn show_error(&mut self, code: &str) {
        let (label, en, zh) = match code {
            "project_consent_required" => (
                "Error",
                "This project may not use OpenAI yet. Use /login to allow it.",
                "本项目还没有获准使用 OpenAI。请用 /login 授权。",
            ),
            "credential_unavailable" => (
                "Error",
                "There is no usable OpenAI key. Use /login to save one.",
                "没有可用的 OpenAI 密钥。请用 /login 保存密钥。",
            ),
            "task_running" => (
                "Notice",
                "Press Esc to stop the task first, or wait until it is done.",
                "请先按 Esc 停止任务，或等它完成。",
            ),
            "init_needs_writes" => (
                "Notice",
                "This mode cannot write AGENTS.md. Use /permissions ask first.",
                "当前模式不能写 AGENTS.md。请先用 /permissions ask 切换。",
            ),
            "no_reply" => (
                "Notice",
                "There is no reply to copy yet.",
                "还没有可以复制的答复。",
            ),
            "clipboard_unavailable" => (
                "Error",
                "The clipboard is not available here. Select the text in the terminal instead.",
                "此处无法使用剪贴板。请直接在终端里选中文字复制。",
            ),
            "interrupted" => ("Stopped", "Completed work was kept.", "已保留完成的工作。"),
            "editor_missing" => (
                "Error",
                "Set VISUAL or EDITOR to your editor, for example \"code --wait\".",
                "请把 VISUAL 或 EDITOR 设为你的编辑器，例如 \"code --wait\"。",
            ),
            "editor_failed" => (
                "Error",
                "The editor reported an error. The draft is unchanged.",
                "编辑器报告了错误，输入内容没有改动。",
            ),
            "image_attached" => (
                "Error",
                "Press Esc to remove the attached image first.",
                "请先按 Esc 移除已附图片。",
            ),
            _ => {
                let english = ievolve_runtime::model_hint(code);
                let chinese = display::error_hint_zh(code);
                let message = |hint: Option<&str>| {
                    hint.map_or_else(|| code.to_owned(), |s| format!("{code}  {s}"))
                };
                self.chat
                    .push_localized("Error", message(english), message(chinese.or(english)));
                return;
            }
        };
        self.chat.push_localized(label, en.into(), zh.into());
    }

    fn reviewing(&self) -> bool {
        self.worker.as_ref().is_some_and(Worker::reviewing)
    }

    fn finish(&mut self, result: Result<(), String>) {
        let Some(worker) = self.worker.take() else {
            return;
        };
        self.clock.stop();
        self.focus = None;
        self.chat.finish();
        if worker.reviewing() {
            if let Err(code) = result {
                self.show_error(&code);
            }
            return;
        }
        if let Some(prompt) = self.prompt.take() {
            self.input = prompt.saved;
        }
        self.chat.pending_goal = None;
        self.turn = None;
        let failed = result.is_err();
        let starting = std::mem::take(&mut self.starting);
        let direct = std::mem::take(&mut self.direct);
        let mut planned = false;
        if (starting || self.options.launch.plan.is_some()) && !self.watch {
            if let Err(code) = self.refresh_plan() {
                self.show_error(&code);
            } else if self.plan == PlanState::None {
                self.options.launch.plan = None;
            } else if starting {
                // Work did not start, so the plan still waits.
                self.options.launch.plan = Some(self.options.launch.mode);
            } else {
                planned = !failed && !direct && matches!(self.plan, PlanState::Proposed(_));
            }
        }
        let previous = self.queue.clone();
        let next = self.next_goal(&worker.control, result);
        drop(worker);
        if self.queue != previous
            && let Err(code) = self.save_queue()
        {
            self.queue = previous;
            self.show_error(&code);
            return;
        }
        match next {
            Some(goal) => {
                if let Err(code) = self.send(goal.text, goal.pasted) {
                    self.show_error(&code);
                }
            }
            None if planned => self.offer_plan(),
            None => {}
        }
    }

    fn next_goal(
        &mut self,
        control: &ievolve_runtime::Control,
        result: Result<(), String>,
    ) -> Option<Submission> {
        if let Err(e) = result {
            self.show_error(&e);
            if ievolve_runtime::model_hint(&e).is_some() {
                let pending = control.take_pending().len() + self.queue.len();
                self.queue.clear();
                if pending > 0 {
                    let noun = if pending == 1 { "message" } else { "messages" };
                    self.chat.push_localized(
                        "Stopped",
                        format!("{pending} queued {noun} left unsent."),
                        format!("队列中有 {pending} 条消息未发送。"),
                    );
                }
                return None;
            }
        }
        if self.watch || control.cancelled() {
            self.queue.clear();
            return None;
        }
        // Enter may race the final provider reply. Preserve that message
        // ahead of Tab submissions even if the run has just finished.
        for pending in control.take_pending().into_iter().rev() {
            // Steering was already recorded on entry. Never promote a
            // delayed paste to a user requirement.
            self.queue.push_front(Submission {
                text: pending,
                pasted: true,
            });
        }
        self.queue.pop_front()
    }

    fn drain(&mut self, width: u16) -> bool {
        let mut old_height = None;
        let mut changed = false;
        while let Some(worker) = &self.worker {
            let notice = worker.rx.try_recv();
            if !matches!(notice, Err(TryRecvError::Empty)) {
                if !changed && self.scroll > 0 {
                    old_height = Some(view::history_rows(
                        &self.chat.lines,
                        width,
                        self.options.display,
                        self.detailed(),
                    ));
                }
                changed = true;
            }
            match notice {
                Ok(Notice::LineStats(message, stats)) => self.chat.line_stats(message, stats),
                Ok(Notice::Tool(update)) => self.chat.tool(update),
                Ok(Notice::Waited(delay)) => self.chat.waited(delay),
                Ok(Notice::Phase(phase)) => {
                    if phase == ievolve_runtime::Phase::Verifying {
                        self.chat.begin_check();
                    }
                    self.phase = phase;
                    self.focus = Some(Instant::now());
                    self.last_delta = None;
                }
                Ok(Notice::Output(u, at)) => {
                    self.last_delta =
                        matches!(&u.event, AgentEvent::Text(_) | AgentEvent::Thinking(_))
                            .then_some(at);
                    if self.watch
                        && matches!(
                            u.event,
                            AgentEvent::Session { .. }
                                | AgentEvent::Rewound { .. }
                                | AgentEvent::Compacted { .. }
                        )
                        && let Err(code) = self.refresh_model()
                    {
                        self.show_error(&code);
                    }
                    // The session now holds the requirements of this message.
                    if matches!(u.event, AgentEvent::Acceptance(_)) {
                        self.options.launch.requirements_saved();
                    }
                    if self.watch {
                        self.chat.apply_shared(u.event);
                    } else {
                        self.chat.apply_live(u.event, at);
                    }
                }
                Ok(Notice::Approval(decision, reply)) => {
                    self.ask(Asked::Approval(decision, reply));
                }
                Ok(Notice::Question(options, reply)) => {
                    self.ask(Asked::Question(Question::new(options), reply));
                }
                Ok(Notice::End(result)) => self.finish(result),
                Err(TryRecvError::Disconnected) => self.finish(Err("worker_failed".into())),
                Err(TryRecvError::Empty) => break,
            }
        }
        if self.scroll > 0
            && let Some(old) = old_height
        {
            let height = view::history_rows(
                &self.chat.lines,
                width,
                self.options.display,
                self.detailed(),
            );
            self.scroll = self
                .scroll
                .saturating_add(height)
                .saturating_sub(old)
                .min(height);
        }
        changed
    }

    /// Show what the task waits for. The draft comes back afterwards.
    fn ask(&mut self, asked: Asked) {
        let stopped =
            |w: &Worker| w.reviewing() || w.control.cancelled() || w.control.pause_pending();
        if self.worker.as_ref().is_none_or(stopped) {
            return;
        }
        self.recall.cancel_search(&mut self.input);
        self.focus = None;
        self.picker = None;
        self.scroll = 0;
        self.prompt = Some(Prompt::new(asked, std::mem::take(&mut self.input)));
    }

    fn status(&self) -> Status {
        if self.watch {
            Status::Watch
        } else if let Some(prompt) = &self.prompt {
            if prompt.decision().is_some() {
                Status::Approval
            } else {
                Status::Question
            }
        } else if let Some(w) = &self.worker {
            match (w.reviewing(), w.control.cancelled()) {
                (true, false) => Status::Reviewing,
                (true, true) => Status::StoppingReview,
                (false, true) => Status::Stopping,
                (false, false) => Status::Running,
            }
        } else if !self.pictures.is_empty() {
            Status::Attached
        } else if self.input.text.is_empty() {
            Status::Ready
        } else {
            Status::Editing
        }
    }

    // This is a display action even when the editor is locked for review.
    fn language_shortcut(&mut self, key: event::KeyEvent) -> bool {
        if keymap::action(key) != Some(Action::Language) || key.kind != event::KeyEventKind::Press {
            return false;
        }
        let lang = &mut self.options.display.language;
        *lang = lang.switched();
        true
    }

    fn pause_shortcut(&mut self, key: event::KeyEvent) -> bool {
        use ievolve_runtime::PauseState;
        if keymap::action(key) != Some(Action::Pause)
            || key.kind != event::KeyEventKind::Press
            || self.watch
        {
            return false;
        }
        let Some(worker) = self.worker.as_ref().filter(|w| !w.reviewing()) else {
            return false;
        };
        match worker.control.pause_state() {
            PauseState::Running(token) => {
                if worker.control.request_pause(token) {
                    // Dropping the sender withdraws an unanswered prompt.
                    // Keep the user's draft, steering messages and queue.
                    if let Some(prompt) = self.prompt.take() {
                        self.input = prompt.saved;
                    }
                }
            }
            PauseState::Paused(token) => {
                worker.control.resume_paused(token);
            }
            PauseState::Requested => {}
            PauseState::Inactive => return false,
        }
        true
    }

    fn accepts_key(&self, key: crossterm::event::KeyEvent) -> bool {
        let action = keymap::action(key);
        if self.status() == Status::Stopping && matches!(action, Some(Action::Enter | Action::Tab))
        {
            return false;
        }
        if let Some(d) = self.prompt.as_ref().and_then(Prompt::decision)
            && !d.readable.get()
        {
            return matches!(
                action,
                Some(Action::Escape | Action::Interrupt | Action::Leave)
            );
        }
        true
    }
}

#[cfg(test)]
mod tests;
