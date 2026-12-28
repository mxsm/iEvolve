//! Interactive terminal client of the runtime.
mod checks;
mod decision;
mod display;
mod review;
pub use checks::excerpt as check_excerpt;
use display::Status;
pub use display::{DisplayOptions, Language, Motion, Theme};
mod input;
mod motion;
mod packs;
use std::time::Instant;
mod transcript;
mod view;
mod worker;
use crossterm::{
    event::{self, DisableBracketedPaste, EnableBracketedPaste, Event},
    execute,
};
use ievolve_core::AgentEvent;
use ievolve_runtime::{
    CloudAccess, Fault, LaunchOptions, PROFILES, Picture, PlanState, Selection, SessionApprovals,
    SessionMode, Submission, select,
};
use input::{Editor, Intent};
use std::{
    collections::VecDeque,
    io::{self, IsTerminal},
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, TryRecvError},
    time::Duration,
};
use transcript::Transcript;
use worker::{Notice, Run, Worker};

pub struct Options {
    pub display: DisplayOptions,
    pub project: PathBuf,
    pub id: Option<String>,
    /// A message from the command line to send when the interface opens.
    pub prompt: Option<String>,
    pub selection: Option<Selection>,
    pub launch: LaunchOptions,
    /// Images from the command line for the first message.
    pub pictures: Vec<Picture>,
    pub record: Option<PathBuf>,
}

struct Prompt {
    decision: Option<decision::Decision>,
    saved: Editor,
    approval: bool,
    reply: Sender<String>,
}

/// Automatic mode needs a working sandbox. A check takes about a second, so it
/// runs beside the interface.
#[derive(Default)]
enum Sandbox {
    #[default]
    Unknown,
    Checking(Receiver<Option<Fault>>),
    Ready,
}

/// Sent when the user accepts a plan. The plan itself is already in the session.
const START_PLAN: &str = "Start work on the approved plan.";

struct App {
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
    audit: bool,
}

impl App {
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
            audit: false,
        };
        if let Some(id) = app.options.id.as_deref() {
            let project = &app.options.project;
            match app.client.claim(project, Some(id)) {
                Ok((owner, _)) => app.client = owner,
                Err(e) if e.code == "session_busy" => app.watch = true,
                Err(e) => return Err(e.code),
            }
            let mut after = 0;
            for update in app.client.events(project, id, 0).map_err(|e| e.code)? {
                after = update.sequence;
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

    /// A session that was planning goes on planning until the user approves the
    /// plan or chooses another mode.
    fn resume_plan(&mut self) -> Result<(), String> {
        self.refresh_plan()?;
        if self.plan != PlanState::None {
            if self.options.launch.plan.is_none() {
                self.options.launch.choose(SessionMode::Plan);
            }
            self.explain_plan();
        }
        Ok(())
    }

    fn refresh_plan(&mut self) -> Result<(), String> {
        let id = self.options.id.as_deref().ok_or("session_missing")?;
        self.plan = self
            .client
            .plan_state(&self.options.project, id)
            .map_err(|e| e.code)?;
        Ok(())
    }

    fn explain_plan(&mut self) {
        match self.plan {
            PlanState::None => {}
            PlanState::Drafting => self.chat.push_localized(
                "Plan",
                "This session is planning. Send a message to continue, or use /permissions ask to stop planning.".into(),
                "此会话正在制定计划。可以继续发送消息，或用 /permissions ask 退出计划模式。".into(),
            ),
            PlanState::Proposed(_) => self.chat.push_localized(
                "Plan",
                "The plan is ready. Use /plan approve to review it and start work, or send a message to change it.".into(),
                "计划已写好。用 /plan approve 核对并开始执行，或发送消息继续修改。".into(),
            ),
        }
    }

    fn images_supported(&self) -> Result<(), String> {
        let selection = self.options.selection.clone().unwrap_or_default();
        if !ievolve_runtime::profile(&selection.model)
            .map_err(|e| e.code)?
            .images
        {
            return Err("images_unsupported".into());
        }
        Ok(())
    }

    /// Choose the mode for the next message. A running task keeps its own.
    fn choose_mode(&mut self, mode: SessionMode) {
        self.options.launch.choose(mode);
        let name = mode.name();
        if self.worker.is_some() {
            self.chat.push_localized(
                "Permissions",
                format!("The next message uses {name} mode."),
                format!("下一条消息改用 {name} 模式。"),
            );
        } else {
            self.chat.push_localized(
                "Permissions",
                format!("Now in {name} mode."),
                format!("已切换到 {name} 模式。"),
            );
        }
    }

    fn check_sandbox(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(ievolve_runtime::sandbox_fault()));
        self.sandbox = Sandbox::Checking(rx);
        self.chat.push_localized(
            "Permissions",
            "Checking the sandbox for auto mode.".into(),
            "正在检查沙箱，通过后切换到 auto 模式。".into(),
        );
    }

    /// Finish a change to automatic mode once the check has a result.
    fn sandbox_checked(&mut self) -> bool {
        let Sandbox::Checking(result) = &self.sandbox else {
            return false;
        };
        let fault = match result.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Some(Fault::Inconclusive),
            Ok(fault) => fault,
        };
        if let Some(fault) = fault {
            self.sandbox = Sandbox::Unknown;
            self.auto_unavailable(fault);
        } else {
            self.sandbox = Sandbox::Ready;
            self.choose_mode(SessionMode::Auto);
        }
        true
    }

    fn auto_unavailable(&mut self, fault: Fault) {
        let (en, zh) = display::sandbox_fault(fault);
        let mode = self.options.launch.session_mode().name();
        self.chat.push_localized(
            "Permissions",
            format!("Auto mode is unavailable. {en} Still in {mode} mode."),
            format!("不能使用 auto 模式。{zh}仍为 {mode} 模式。"),
        );
    }

    fn change_mode(&mut self, mode: Option<SessionMode>) {
        // A newer choice replaces one that still waits for the sandbox.
        if mode.is_some() && matches!(self.sandbox, Sandbox::Checking(_)) {
            self.sandbox = Sandbox::Unknown;
        }
        match mode {
            Some(SessionMode::Auto) if !matches!(self.sandbox, Sandbox::Ready) => {
                self.check_sandbox();
            }
            Some(mode) => self.choose_mode(mode),
            None => {
                let mode = self.options.launch.session_mode().name();
                self.chat.push_localized(
                    "Permissions",
                    format!("Now {mode}. Use /permissions with one of these modes.\nask  Ask before each edit and command\nauto  Edit files and run sandboxed commands without asking\nplan  Propose a plan without changing files\nread-only  Inspect files only"),
                    format!("当前为 {mode}。用 /permissions 加模式名切换。\nask  每次改文件或运行命令前询问\nauto  直接改文件，在沙箱里直接运行命令\nplan  只制定计划，不改文件\nread-only  只读文件"),
                );
            }
        }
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
            || key.kind != event::KeyEventKind::Press
            || !key.modifiers.is_empty()
        {
            return Ok(false);
        }
        let old = self.queue.clone();
        let next = match key.code {
            event::KeyCode::Esc => {
                self.queue.clear();
                None
            }
            event::KeyCode::Tab => self.queue.pop_front(),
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

    /// Submit the prompt from the command line as if the user had typed it.
    fn submit_prompt(&mut self) {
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
            false,
            |name| self.client.is_skill(&self.options.project, name),
        );
        if let Err(code) = self.handle(intent) {
            self.show_error(&code);
        }
    }

    fn send(&mut self, goal: String, pasted: bool) -> Result<(), String> {
        self.begin(goal, pasted, false)
    }

    fn begin(&mut self, goal: String, pasted: bool, approve_plan: bool) -> Result<(), String> {
        let project = self.options.project.clone();
        if self.options.id.is_none() {
            let (owner, id) = self.client.claim(&project, None).map_err(|e| e.code)?;
            self.client = owner;
            self.options.id = Some(id);
        }
        let id = self.options.id.clone().ok_or("session_missing")?;
        if !approve_plan && self.options.launch.plan.is_none() && self.plan != PlanState::None {
            self.client.leave_plan(&project, &id).map_err(|e| e.code)?;
            self.plan = PlanState::None;
        }
        self.turn = Some(if approve_plan {
            self.options.launch.mode.into()
        } else {
            self.options.launch.session_mode()
        });
        self.chat.pending_goal = Some(goal.clone());
        self.phase = ievolve_runtime::Phase::Working;
        self.last_delta = None;
        self.clock.start(Instant::now());
        self.focus = None;
        self.worker = Some(Worker::start(Run {
            pasted,
            pictures: std::mem::take(&mut self.pictures),
            client: self.client.clone(),
            project,
            id,
            launch: self.options.launch.clone(),
            approve_plan,
            approvals: self.approvals.clone(),
            goal,
            record: self.options.record.take(),
        }));
        Ok(())
    }

    fn show_error(&mut self, code: &str) {
        let (label, en, zh) = match code {
            "project_consent_required" => (
                "Error",
                "Run ievolve egress allow openai in this project first.",
                "请先在本项目中运行 ievolve egress allow openai。",
            ),
            "credential_unavailable" => (
                "Error",
                "Import a credential with ievolve login --from-file <path>.",
                "请用 ievolve login --from-file <path> 导入凭据。",
            ),
            "interrupted" => ("Stopped", "Completed work was kept.", "已保留完成的工作。"),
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

    fn memory(&mut self, command: &str) -> Result<(), String> {
        let p = &self.options.project;
        let preview = self.deletion.take();
        let view = if let Some(id) = command.strip_prefix("/memory confirm-delete ") {
            let (id, notes) = match id.strip_suffix(" notes") {
                Some(id) => (id, true),
                None => (id, false),
            };
            let plan = preview
                .filter(|d| d.target.to_string() == id)
                .ok_or("preview_required")?;
            self.client.forget_memory(p, &plan, notes)
        } else {
            self.client.memory_command(p, command)
        }
        .map_err(|e| e.code)?;
        if view.lines.is_empty() {
            self.chat
                .push_localized("Memory", "No entries.".into(), "暂无记录。".into());
        }
        for line in view.lines {
            self.chat.push(format!("Memory  {line}"));
        }
        if let Some(check) = view.check {
            let id = check.id;
            self.chat.push_localized(
                "Memory",
                format!("To run the command, use ievolve memory check {id} in a shell."),
                format!("请在终端中执行 ievolve memory check {id} 来运行检查。"),
            );
        }
        if let Some(plan) = view.deletion {
            let id = plan.target;
            self.chat.push_localized(
                "Memory",
                format!(
                    "Review everything above. To erase it, type /memory confirm-delete {id} now."
                ),
                format!("请核对上方内容。如要删除，请输入 /memory confirm-delete {id}。"),
            );
            if !plan.notes.is_empty() {
                self.chat.push_localized("Memory",
                    format!("To erase the unconfirmed notes too, type /memory confirm-delete {id} notes instead."),
                    format!("如需同时删除未确认的笔记，请改用 /memory confirm-delete {id} notes。"));
            }
            self.deletion = Some(plan);
        }
        Ok(())
    }

    fn attach(&mut self, read: impl FnOnce() -> Result<Picture, String>) -> Result<(), String> {
        if self.watch || self.prompt.is_some() || self.worker.is_some() {
            return Err("invalid_submission".into());
        }
        self.images_supported()?;
        if self.pictures.len() >= 2 {
            return Err("image_limit".into());
        }
        self.pictures.push(read()?);
        Ok(())
    }

    fn reviewing(&self) -> bool {
        self.worker.as_ref().is_some_and(Worker::reviewing)
    }

    fn handle(&mut self, intent: Intent) -> Result<(), String> {
        if !matches!(intent, Intent::Memory(_) | Intent::None | Intent::Scroll(_)) {
            self.deletion = None;
        }
        let (intent, pasted) = match intent {
            Intent::Outside(inner) => (*inner, true),
            other => (other, false),
        };
        if self.reviewing()
            && !matches!(
                intent,
                Intent::None | Intent::Scroll(_) | Intent::Quit | Intent::Stop
            )
        {
            return Err("review_in_progress".into());
        }
        if !self.pictures.is_empty()
            && !matches!(
                intent,
                Intent::ClearDraft
                    | Intent::Send(_)
                    | Intent::None
                    | Intent::Scroll(_)
                    | Intent::Quit
                    | Intent::PasteImage
            )
        {
            return Err("image_attached".into());
        }
        match intent {
            Intent::ClearDraft=>self.pictures.clear(),
            Intent::PasteImage=>self.attach(||{
                let data=arboard::Clipboard::new().and_then(|mut c|c.get_image()).map_err(|_|"clipboard_image_unavailable")?;
                Picture::rgba(data.width,data.height,data.bytes.into_owned()).map_err(|e|e.code)
            })?,
            Intent::Skills=>{
                for line in self.client.skills(&self.options.project){
                    self.chat.push(line);
                }
            },
            Intent::Memory(command)=>self.memory(&command)?,
            Intent::Packs(query) => {
                if pasted || self.watch || self.worker.is_some() || self.prompt.is_some() {
                    return Err("invalid_submission".into());
                }
                #[cfg(feature = "learning")]
                if matches!(query, packs::Query::Wrong(_, _)) && !self.queue.is_empty() {
                    return Err("invalid_submission".into());
                }
                packs::show(&mut self.chat, &self.client, &self.options.project, self.options.launch.mode, query);
            }
            Intent::Review(target) => {
                if pasted || self.watch || self.worker.is_some() || self.prompt.is_some() {
                    return Err("invalid_submission".into());
                }
                self.last_delta = None;
                self.phase = ievolve_runtime::Phase::Working;
                self.worker = Some(Worker::review(
                    self.client.clone(),
                    self.options.project.clone(),
                    target,
                    self.options.launch.limits,
                    self.options.record.take(),
                ));
            }
            Intent::Outside(_) => return Err("invalid_submission".into()),
            Intent::Language(target) => {
                if pasted || self.watch || self.worker.is_some() || self.prompt.is_some() {
                    return Err("invalid_submission".into());
                }
                let lang = &mut self.options.display.language;
                *lang = target.unwrap_or_else(|| lang.switched());
            }
            Intent::Models => {
                self.chat.push_localized("Model",
                    "Use /model <name> [effort] to switch.".into(),
                    "输入 /model <name> [effort] 切换模型。".into());
                for p in PROFILES {
                    let profile = |l: Language| format!(
                        "{}  ·  {}  ·  {} {}\n{}  ·  {}  ·  {}\n{}  {}",
                        p.name,
                        p.destination,
                        p.context,
                        l.text("tokens", "词元"),
                        if p.tools { l.text("tools", "支持工具") } else { l.text("no tools", "不支持工具") },
                        if p.images { l.text("images", "支持图片") } else { l.text("no images", "不支持图片") },
                        p.edit_format,
                        l.text("Effort", "推理强度"),
                        p.efforts.join(", ")
                    );
                    self.chat.push_localized("Model", profile(Language::English), profile(Language::Chinese));
                }
            }
            Intent::Mode(mode) => self.change_mode(mode),
            Intent::Plan(goal) => {
                self.change_mode(Some(SessionMode::Plan));
                match goal {
                    Some(goal) if self.worker.is_some() => {
                        return self.handle(Intent::Queue(goal));
                    }
                    Some(goal) => self.send(goal, false)?,
                    None => {}
                }
            }
            Intent::ApprovePlan => {
                if self.watch || self.worker.is_some() || self.prompt.is_some() {
                    return Err("invalid_submission".into());
                }
                if !matches!(self.plan, PlanState::Proposed(_)) {
                    return Err("no_pending_plan".into());
                }
                self.begin(START_PLAN.into(), false, true)?;
            }
            Intent::Model(name, effort) => {
                let selection = select(&name, effort.as_deref()).map_err(|e| e.code)?;
                self.change_model(selection)?;
            }
            Intent::Quit | Intent::None => return Ok(()),
            Intent::ToggleReview => {
                if let Some(decision) = self.prompt.as_mut().and_then(|p| p.decision.as_mut()) {
                    decision.toggle();
                }
            }
            Intent::Scroll(n) => {
                if let Some(decision) = self.prompt.as_ref().and_then(|p| p.decision.as_ref()) {
                    decision.scroll(n);
                    return Ok(());
                }
                self.scroll = self.scroll.saturating_add_signed(n);
                return Ok(());
            }
            Intent::Send(goal) => self.send(goal, pasted)?,
            Intent::Queue(goal) => {
                self.queue.push_back(Submission { text: goal, pasted });
                if let Err(error) = self.save_queue() {
                    if let Some(unsaved) = self.queue.pop_back() {
                        self.input.text = unsaved.text;
                        self.input.cursor = self.input.text.len();
                        self.input.pasted = unsaved.pasted;
                    }
                    return Err(error);
                }
            }
            Intent::Steer(text) => {
                if let Some(worker) = &self.worker {
                    let id = self.options.id.as_deref().ok_or("session_missing")?;
                    self.client
                        .record_steering(&self.options.project, id, &text, pasted)
                        .map_err(|e| e.code)?;
                    worker.control.steer(text.clone());
                    self.chat.push(format!("You  {text}"));
                }
            }
            Intent::Stop => {
                if let Some(worker) = &self.worker {
                    worker.control.cancel();
                }
                if let Some(prompt) = self.prompt.take() {
                    self.input = prompt.saved;
                }
                if !self.queue.is_empty() {
                    self.queue.clear();
                    self.save_queue()?;
                }
            }
            Intent::Answer(text) => {
                let unreadable = self.prompt.as_ref().is_some_and(|prompt| {
                    prompt.approval && prompt.decision.as_ref().is_none_or(|d| !d.readable.get())
                });
                if unreadable && ievolve_runtime::ApprovalReply::typed(&text).allows() {
                    return Ok(());
                }
                if let Some(prompt) = self.prompt.take() {
                    self.input = prompt.saved;
                    prompt.reply.send(text).map_err(|_| "prompt_expired")?;
                }
            }
            Intent::Undo(n) => {
                let id = self.options.id.as_deref().ok_or("session_missing")?;
                self.client
                    .undo(&self.options.project, id, n)
                    .map_err(|e| e.code)?;
                self.chat.apply(AgentEvent::Rewound { message: n });
                self.refresh_model()?;
            }
            Intent::Compact => {
                let id = self.options.id.as_deref().ok_or("session_missing")?;
                let summary = self
                    .client
                    .compact(&self.options.project, id, self.options.launch.mode)
                    .map_err(|e| e.code)?;
                self.chat.apply(AgentEvent::Compacted { summary });
            }
            Intent::Fork(n, destination) => {
                let id = self.options.id.as_deref().ok_or("session_missing")?;
                let project = &self.options.project;
                let target = destination
                    .unwrap_or_else(|| project.with_file_name(format!("ievolve-{id}-{n}")));
                let child = self
                    .client
                    .fork(project, id, n, &target)
                    .map_err(|e| e.code)?;
                let path = target.canonicalize().map_err(|_| "fork_unavailable")?;
                let (client, _) = self.client.claim(&path, Some(&child)).map_err(|e| e.code)?;
                self.client = client;
                self.options.id = Some(child);
                self.options.project = path;
                self.refresh_model()?;
                self.chat = Transcript::default();
                self.chat.push_localized("Fork",
                    "New project. Cloud access requires separate permission.".into(),
                    "已创建新项目。访问云端需要单独授权。".into());
            }
            Intent::Invalid => self.chat.push_localized("",
                "Change what needs approval with /permissions or /plan.\nWhen idle, use /lang en, /lang zh-CN, /skills, /remember, /memory, /model, /compact, /undo N or /fork N [new-directory].\nReview with /review, /review branch BRANCH BASE or /review commit ID.".into(),
                "用 /permissions 或 /plan 修改权限模式。\n空闲时可用 /lang en、/lang zh-CN、/skills、/remember、/memory、/model、/compact、/undo N 或 /fork N [new-directory]。\n审查变更请用 /review、/review branch BRANCH BASE 或 /review commit ID。".into()),
        }
        self.scroll = 0;
        Ok(())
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
        if self.options.launch.plan.is_some() && !self.watch {
            if let Err(code) = self.refresh_plan() {
                self.show_error(&code);
            } else if self.plan == PlanState::None {
                // The user approved the plan during this message.
                self.options.launch.plan = None;
            } else if !failed {
                self.explain_plan();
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
        if let Some(goal) = next
            && let Err(code) = self.send(goal.text, goal.pasted)
        {
            self.show_error(&code);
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
                        self.audit,
                    ));
                }
                changed = true;
            }
            match notice {
                Ok(Notice::LineStats(message, stats)) => self.chat.line_stats(message, stats),
                Ok(Notice::Command(update)) => self.chat.command(update),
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
                Ok(Notice::Prompt {
                    approval,
                    reply,
                    preview,
                    details,
                    command,
                }) => {
                    if !worker.reviewing() && !worker.control.cancelled() {
                        self.focus = None;
                        self.prompt = Some(Prompt {
                            decision: approval.then(|| {
                                let mut decision = decision::Decision::new(preview, details);
                                decision.command = command;
                                decision
                            }),
                            approval,
                            reply,
                            saved: std::mem::take(&mut self.input),
                        });
                        self.scroll = 0;
                    }
                }
                Ok(Notice::End(result)) => self.finish(result),
                Err(TryRecvError::Disconnected) => self.finish(Err("worker_failed".into())),
                Err(TryRecvError::Empty) => break,
            }
        }
        if self.scroll > 0
            && let Some(old) = old_height
        {
            let height =
                view::history_rows(&self.chat.lines, width, self.options.display, self.audit);
            self.scroll = self
                .scroll
                .saturating_add(height)
                .saturating_sub(old)
                .min(height);
        }
        changed
    }

    fn status(&self) -> Status {
        if self.watch {
            Status::Watch
        } else if let Some(prompt) = &self.prompt {
            if prompt.approval {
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
        if key.code != event::KeyCode::F(4)
            || !key.modifiers.is_empty()
            || key.kind != event::KeyEventKind::Press
        {
            return false;
        }
        let lang = &mut self.options.display.language;
        *lang = lang.switched();
        true
    }

    /// The mode of the running message, and the next one if it differs.
    fn mode_label(&self) -> String {
        let next = self.options.launch.session_mode().name();
        match self.turn.map(SessionMode::name) {
            Some(now) if now != next => format!("{now} → {next}"),
            _ => next.into(),
        }
    }

    fn accepts_key(&self, key: crossterm::event::KeyEvent) -> bool {
        use crossterm::event::{KeyCode, KeyModifiers};
        if self.status() == Status::Stopping && matches!(key.code, KeyCode::Enter | KeyCode::Tab) {
            return false;
        }
        if let Some(d) = self.prompt.as_ref().and_then(|p| p.decision.as_ref())
            && !d.readable.get()
        {
            return key.code == KeyCode::Esc
                || (key.code == KeyCode::Char('c')
                    && key.modifiers.contains(KeyModifiers::CONTROL));
        }
        true
    }

    fn screen(&mut self, terminal: &mut ratatui::DefaultTerminal) -> io::Result<()> {
        let mut dirty = true;
        let mut prior = None;
        let mut handoff = motion::Handoff::default();
        let mut last_caption = None;
        let mut displayed_language = self.options.display.language;
        let mut last_jobs = Vec::new();
        let mut size = terminal.size()?;
        #[cfg(feature = "learning")]
        packs::notices::startup(&mut self.chat, self.watch, || {
            self.client.pack_notices(&self.options.project)
        });
        #[cfg(feature = "learning")]
        let idle = if self.watch {
            None
        } else {
            self.client.idle_worker(&self.options.project).ok()
        };
        loop {
            dirty |= self.drain(size.width);
            dirty |= self.sandbox_checked();
            let now = Instant::now();
            let status = self.status();
            #[cfg(feature = "learning")]
            if let Some(worker) = &idle {
                worker.update(&self.options.project, status == Status::Ready);
            }
            let running = status == Status::Running && self.scroll == 0;
            let animate = self.options.display.motion == Motion::Full;
            let tool = if status == Status::Running {
                self.chat.lines.iter().rev().find_map(|row| match row {
                    transcript::Entry::Tool(t) => t.active_since(),
                    _ => None,
                })
            } else {
                None
            };
            if matches!(status, Status::Ready | Status::Editing | Status::Stopping) {
                handoff = motion::Handoff::default();
            }
            let caption = if matches!(status, Status::Approval | Status::Question) {
                handoff.pause();
                (self.phase, false)
            } else {
                handoff.sample(now, self.phase, tool)
            };
            dirty |= last_caption != Some(caption);
            last_caption = Some(caption);
            let focus = tool
                .or_else(|| self.last_delta.map(motion::reply_focus))
                .or(self.focus);
            // Terminal setup can take longer than the welcome animation.
            if prior.is_none() && self.options.id.is_none() && !self.watch && animate {
                self.clock = motion::Clock::open(now);
            }
            let mut motion = self.clock.frame(now, animate, focus, running);
            motion.hide_tool = !caption.1;
            let stage = (status == Status::Running).then(|| {
                if let Some(id) = tool.filter(|_| caption.1) {
                    motion::Stage::Tool(id)
                } else if self.last_delta.is_some() {
                    motion::Stage::Reply
                } else {
                    motion::Stage::Phase(caption.0)
                }
            });
            let seconds = self.clock.stage_seconds(now, stage);
            if running {
                motion.stage_seconds = seconds;
            }
            let deadline = self.clock.deadline(now, animate, focus, running);
            let jobs = self
                .worker
                .as_ref()
                .map(|w| w.control.jobs())
                .unwrap_or_default();
            if dirty || prior != Some(motion) || last_jobs != jobs {
                dirty = false;
                prior = Some(motion);
                last_jobs = jobs;
                let mode = self.mode_label();
                let path = self.options.project.to_string_lossy();
                let project = path.strip_prefix(r"\\?\").unwrap_or(&path);
                let model = self
                    .options
                    .selection
                    .as_ref()
                    .map(|s| {
                        let target = if s.local() { "local" } else { "OpenAI" };
                        format!("{} · {} · {target}", s.model, s.effort)
                    })
                    .unwrap_or_default();
                view::present_frame(
                    terminal,
                    displayed_language,
                    view::View {
                        project,
                        model: &model,
                        session: self.options.id.as_deref(),
                        mode: &mode,
                        status: self.status(),
                        undo: self.chat.undo_message(),
                        decision: self.prompt.as_ref().and_then(|p| p.decision.as_ref()),
                        phase: caption.0,
                        streaming: self.last_delta.is_some(),
                        menu: if matches!(self.status(), Status::Editing) {
                            self.input.menu()
                        } else {
                            None
                        },
                        lines: &self.chat.lines,
                        input: &self.input.text,
                        cursor: self.input.cursor,
                        jobs: &last_jobs,
                        motion,
                        queued: self.queue.len(),
                        display: self.options.display,
                        images: self
                            .options
                            .selection
                            .as_ref()
                            .and_then(|s| ievolve_runtime::profile(&s.model).ok())
                            .is_some_and(|p| p.images),
                        attached: self.pictures.len(),
                        scroll: self.scroll,
                        audit: self.audit,
                    },
                )?;
                displayed_language = self.options.display.language;
            }
            let delay = if self.worker.is_some() || matches!(self.sandbox, Sandbox::Checking(_)) {
                Duration::from_millis(25)
            } else {
                Duration::from_secs(30)
            };
            let delay = deadline.map_or(delay, |time| {
                delay.min(time.saturating_duration_since(Instant::now()))
            });
            if !event::poll(delay)? {
                continue;
            }
            let event = event::read()?;
            // Windows can report buffer dimensions rather than the viewport.
            let resized = matches!(event, Event::Resize(..));
            let actual = if resized { terminal.size()? } else { size };
            if interrupts_intro(&event, actual != size) {
                self.clock.skip_intro();
                dirty = true;
            }
            if resized {
                size = actual;
                dirty = true;
            }
            match event {
                Event::Key(key) if self.language_shortcut(key) => continue,
                Event::Key(key) if self.accepts_key(key) => {
                    match self.restored_queue_key(key) {
                        Ok(true) => continue,
                        Err(code) => {
                            self.show_error(&code);
                            continue;
                        }
                        Ok(false) => {}
                    }
                    if key.code == event::KeyCode::F(3)
                        && key.kind == event::KeyEventKind::Press
                        && self.prompt.is_none()
                        && !self.reviewing()
                        && !self.chat.lines.is_empty()
                    {
                        self.audit = !self.audit;
                        self.scroll = 0;
                        continue;
                    }
                    // A review accepts only scrolling, quit and cancellation.
                    let read_only =
                        self.watch || (self.reviewing() && key.code != event::KeyCode::Esc);
                    let intent = self.input.key_with_skills(
                        key,
                        self.worker.is_some(),
                        self.prompt.is_some(),
                        read_only,
                        !self.pictures.is_empty(),
                        |name| self.client.is_skill(&self.options.project, name),
                    );
                    if intent == Intent::Quit {
                        return Ok(());
                    }
                    let intent = match intent {
                        Intent::Scroll(delta) if size.height < 18 && self.prompt.is_none() => {
                            Intent::Scroll(delta.signum())
                        }
                        other => other,
                    };
                    if let Err(code) = self.handle(intent) {
                        self.show_error(&code);
                    }
                }
                // Pasted text can never submit, approve or dismiss a prompt.
                Event::Paste(s) if self.prompt.is_none() && !self.watch && !self.reviewing() => {
                    let text = s
                        .replace(['\n', '\r', '\t'], " ")
                        .replace(char::is_control, "");
                    self.input.pasted = true;
                    self.input.text.insert_str(self.input.cursor, &text);
                    self.input.cursor += text.len();
                }
                _ => {}
            }
        }
    }
}

fn interrupts_intro(event: &Event, changed_size: bool) -> bool {
    match event {
        Event::Key(key) => key.kind != event::KeyEventKind::Release,
        Event::Paste(_) => true,
        Event::Resize(..) => changed_size,
        _ => false,
    }
}

/// The width and height of the terminal in characters.
pub fn terminal_size() -> io::Result<(u16, u16)> {
    ratatui::crossterm::terminal::size()
}

/// Read one line without showing it. Return false if the user cancels. The
/// caller owns the buffer so that it can wipe it, and it never grows.
pub fn read_hidden(line: &mut Vec<u8>) -> io::Result<bool> {
    use event::{KeyCode, KeyEventKind, KeyModifiers};
    struct Raw;
    impl Drop for Raw {
        fn drop(&mut self) {
            let _ = ratatui::crossterm::terminal::disable_raw_mode();
        }
    }
    ratatui::crossterm::terminal::enable_raw_mode()?;
    let _raw = Raw;
    loop {
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        match key.code {
            KeyCode::Enter => return Ok(true),
            KeyCode::Esc => return Ok(false),
            KeyCode::Char('c' | 'd') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return Ok(false);
            }
            KeyCode::Backspace => {
                line.pop();
            }
            // Spaces around a pasted key are easy to miss when nothing shows.
            KeyCode::Char(c) if c.is_whitespace() => {}
            KeyCode::Char(c) => {
                let mut bytes = [0; 4];
                let bytes = c.encode_utf8(&mut bytes).as_bytes();
                if line.len() + bytes.len() <= line.capacity() {
                    line.extend_from_slice(bytes);
                }
            }
            _ => {}
        }
    }
}

pub fn open(client: CloudAccess, mut options: Options) -> Result<(), Box<dyn std::error::Error>> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(options
            .display
            .language
            .text(
                "An interactive terminal is required.",
                "请在交互式终端中运行此命令。",
            )
            .into());
    }
    // A message can go out as soon as the interface opens. Check first.
    let fault =
        (options.launch.session_mode() == SessionMode::Auto).then(ievolve_runtime::sandbox_fault);
    if let Some(Some(_)) = fault {
        options.launch.choose(SessionMode::Ask);
    }
    let mut app = App::open(client, options)?;
    match fault {
        Some(Some(fault)) => app.auto_unavailable(fault),
        Some(None) => app.sandbox = Sandbox::Ready,
        None => {}
    }
    // Register at the interactive entry point, outside worker and replay paths.
    let _ = app.client.remember_project(&app.options.project);
    let mut terminal = ratatui::try_init()?;
    let result = execute!(io::stdout(), EnableBracketedPaste).and_then(|_| {
        app.submit_prompt();
        app.screen(&mut terminal)
    });
    let disable = execute!(io::stdout(), DisableBracketedPaste);
    let restore = ratatui::try_restore();
    result?;
    disable?;
    Ok(restore?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_console_events_do_not_skip_the_welcome_frames() {
        use event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
        let mut enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        assert!(interrupts_intro(&Event::Key(enter), false));
        enter.kind = KeyEventKind::Release;
        assert!(!interrupts_intro(&Event::Key(enter), false));
        assert!(!interrupts_intro(&Event::Resize(96, 26), false));
        assert!(interrupts_intro(&Event::Resize(80, 24), true));
        assert!(interrupts_intro(&Event::Paste("draft".into()), false));
    }

    fn app() -> Result<App, Box<dyn std::error::Error>> {
        Ok(App::open(
            CloudAccess::system()?,
            Options {
                display: DisplayOptions::default(),
                project: "project".into(),
                id: None,
                prompt: None,
                selection: None,
                launch: LaunchOptions::default(),
                pictures: vec![],
                record: None,
            },
        )?)
    }

    #[test]
    fn a_startup_prompt_is_submitted_once_like_typed_text() -> Result<(), Box<dyn std::error::Error>>
    {
        let temp = tempfile::tempdir()?;
        let start = |text: &str| -> Result<App, Box<dyn std::error::Error>> {
            let mut app = app()?;
            app.options.project = temp.path().join("missing");
            app.options.prompt = Some(text.into());
            app.submit_prompt();
            assert!(app.options.prompt.is_none());
            Ok(app)
        };
        let app = start("/lang zh-CN")?;
        assert_eq!(app.options.display.language, Language::Chinese);
        assert!(app.input.text.is_empty() && app.chat.lines.is_empty());
        // An unknown command stays in the draft and never reaches the model.
        let app = start("/unknown")?;
        assert_eq!(app.input.text, "/unknown");
        assert!(app.worker.is_none() && !app.chat.lines.is_empty());
        // A message is sent at once. This project does not exist.
        let app = start("修复空购物车")?;
        assert!(app.input.text.is_empty() && app.worker.is_none());
        assert!(!app.chat.lines.is_empty());
        let mut app = self::app()?;
        app.submit_prompt();
        assert!(app.chat.lines.is_empty() && app.worker.is_none());
        Ok(())
    }

    #[test]
    fn review_never_takes_over_the_conversation_or_queues_another_request()
    -> Result<(), Box<dyn std::error::Error>> {
        use ievolve_runtime::ReviewTarget;
        let temp = tempfile::tempdir()?;
        for id in [None, Some("current".to_owned())] {
            let mut app = app()?;
            app.options.project = temp.path().join("missing");
            app.options.id = id.clone();
            app.options.record = Some(temp.path().join("review.json"));
            app.options.launch.choose(SessionMode::Auto);
            app.handle(Intent::Review(ReviewTarget::Working))?;
            assert_eq!(app.status(), Status::Reviewing);
            assert!(app.options.record.is_none());
            assert!(app.chat.pending_goal.is_none());
            assert_eq!(app.options.id, id);
            assert!(app.handle(Intent::Steer("next".into())).is_err());
            assert!(app.handle(Intent::Queue("next".into())).is_err());
            assert!(app.queue.is_empty());
            app.handle(Intent::Stop)?;
            assert_eq!(app.status(), Status::StoppingReview);
            assert!(app.worker.as_ref().is_some_and(|w| w.control.cancelled()));
            app.finish(Err("interrupted".into()));
            assert_eq!(app.status(), Status::Ready);
            assert_eq!(app.options.id, id);
            assert_eq!(app.options.launch.session_mode(), SessionMode::Auto);
        }
        Ok(())
    }

    #[test]
    fn a_mode_change_waits_for_the_next_message() -> Result<(), Box<dyn std::error::Error>> {
        let mut app = app()?;
        app.handle(Intent::Mode(Some(SessionMode::Ask)))?;
        assert_eq!(app.mode_label(), "ask");
        // The running message keeps the options that it started with.
        let running = app.options.launch.clone();
        app.turn = Some(SessionMode::Ask);
        app.handle(Intent::Mode(Some(SessionMode::ReadOnly)))?;
        assert_eq!(app.mode_label(), "ask → read-only");
        assert_eq!(running.session_mode(), SessionMode::Ask);
        app.turn = None;
        assert_eq!(app.mode_label(), "read-only");
        app.handle(Intent::Mode(None))?;
        assert_eq!(app.mode_label(), "read-only");
        Ok(())
    }

    #[test]
    fn auto_mode_needs_a_working_sandbox() -> Result<(), Box<dyn std::error::Error>> {
        let checked = |app: &mut App, result| -> Result<(), Box<dyn std::error::Error>> {
            let (tx, rx) = std::sync::mpsc::channel();
            app.sandbox = Sandbox::Checking(rx);
            assert!(!app.sandbox_checked());
            tx.send(result)?;
            assert!(app.sandbox_checked());
            Ok(())
        };
        let mut app = app()?;
        app.handle(Intent::Mode(Some(SessionMode::Ask)))?;
        let shown = app.chat.lines.len();
        checked(&mut app, Some(Fault::Bubblewrap))?;
        assert_eq!(app.mode_label(), "ask");
        assert_eq!(app.chat.lines.len(), shown + 1);
        checked(&mut app, None)?;
        assert_eq!(app.mode_label(), "auto");
        // Another choice replaces one that still waits.
        let (tx, rx) = std::sync::mpsc::channel();
        app.sandbox = Sandbox::Checking(rx);
        app.handle(Intent::Mode(Some(SessionMode::Plan)))?;
        let _ = tx.send(None);
        assert!(!app.sandbox_checked());
        assert_eq!(app.mode_label(), "plan");
        Ok(())
    }

    #[test]
    fn a_plan_needs_a_proposal_before_approval() -> Result<(), Box<dyn std::error::Error>> {
        let mut app = app()?;
        for plan in [PlanState::None, PlanState::Drafting] {
            app.plan = plan;
            assert_eq!(
                app.handle(Intent::ApprovePlan),
                Err("no_pending_plan".into())
            );
        }
        app.handle(Intent::Plan(None))?;
        assert_eq!(app.options.launch.session_mode(), SessionMode::Plan);
        assert!(app.worker.is_none());
        Ok(())
    }

    #[test]
    fn clipboard_is_explicit_and_never_read_for_text_only_profiles()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut app = app()?;
        app.attach(|| ievolve_runtime::Picture::rgba(1, 1, vec![255; 4]).map_err(|e| e.code))?;
        assert_eq!(app.status(), Status::Attached);
        app.handle(Intent::ClearDraft)?;
        assert_eq!(app.status(), Status::Ready);
        app.options.selection = Some(select("qwen3:1.7b", None)?);
        assert_eq!(
            app.attach(|| panic!("must not access clipboard")),
            Err("images_unsupported".into())
        );
        Ok(())
    }
    #[test]
    fn late_steering_precedes_the_fifo_and_questions_restore_the_draft()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut app = app()?;
        let control = ievolve_runtime::Control::default();
        control.steer("late".into());
        app.handle(Intent::Queue("one".into()))?;
        app.handle(Intent::Queue("two".into()))?;
        assert_eq!(
            app.next_goal(&control, Ok(())),
            Some(Submission {
                text: "late".into(),
                pasted: true
            })
        );
        assert_eq!(app.next_goal(&control, Ok(())), Some("one".into()));
        assert_eq!(app.next_goal(&control, Ok(())), Some("two".into()));
        app.input.text = "草稿".into();
        app.input.cursor = "草".len();
        app.input.pasted = true;
        let (reply, rx) = std::sync::mpsc::channel();
        app.prompt = Some(Prompt {
            decision: None,
            reply,
            approval: false,
            saved: std::mem::take(&mut app.input),
        });
        assert_eq!(app.status(), Status::Question);
        app.handle(Intent::Answer("yes".into()))?;
        assert_eq!(rx.recv()?, "yes");
        assert!(app.input.pasted && app.input.text == "草稿" && app.input.cursor == "草".len());
        Ok(())
    }

    #[test]
    fn language_switch_keeps_drafts_and_never_answers_an_approval()
    -> Result<(), Box<dyn std::error::Error>> {
        use event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
        let mut app = app()?;
        app.handle(Intent::Language(Some(Language::Chinese)))?;
        assert_eq!(app.options.display.language, Language::Chinese);
        app.handle(Intent::Language(None))?;
        assert_eq!(app.options.display.language, Language::English);
        assert!(app.worker.is_none() && app.chat.lines.is_empty() && app.options.id.is_none());
        app.input.text = "你好 test".into();
        app.input.cursor = "你好".len();
        let (reply, rx) = std::sync::mpsc::channel();
        app.prompt = Some(Prompt {
            approval: true,
            decision: Some(decision::Decision::new(None, Default::default())),
            reply,
            saved: std::mem::take(&mut app.input),
        });
        app.input.text = "ye".into();
        app.input.cursor = 2;
        let mut key = KeyEvent::from(KeyCode::F(4));
        assert!(app.language_shortcut(key));
        key.kind = KeyEventKind::Repeat;
        assert!(!app.language_shortcut(key));
        key.kind = KeyEventKind::Release;
        assert!(!app.language_shortcut(key));
        assert!(!app.language_shortcut(KeyEvent::new(KeyCode::F(4), KeyModifiers::ALT)));
        assert_eq!(app.options.display.language, Language::Chinese);
        assert_eq!(app.status(), Status::Approval);
        assert!(rx.try_recv().is_err() && app.input.text == "ye" && app.input.cursor == 2);
        assert!(!app.accepts_key(KeyCode::Enter.into()));
        app.handle(Intent::Answer("no".into()))?;
        assert_eq!(rx.recv()?, "no");
        assert_eq!(app.input.text, "你好 test");
        assert_eq!(app.input.cursor, "你好".len());
        Ok(())
    }

    #[test]
    fn unreadable_approval_never_grants_permission() -> Result<(), Box<dyn std::error::Error>> {
        let mut app = app()?;
        let (reply, rx) = std::sync::mpsc::channel();
        app.prompt = Some(Prompt {
            approval: true,
            decision: Some(decision::Decision::new(None, Default::default())),
            reply,
            saved: Editor::default(),
        });
        for ch in "yes".chars() {
            assert!(!app.accepts_key(crossterm::event::KeyCode::Char(ch).into()));
        }
        assert!(!app.accepts_key(crossterm::event::KeyCode::Enter.into()));
        assert!(app.accepts_key(crossterm::event::KeyCode::Esc.into()));
        app.handle(Intent::Answer("yes".into()))?;
        assert!(rx.try_recv().is_err() && app.prompt.is_some());
        app.handle(Intent::Answer("no".into()))?;
        assert_eq!(rx.recv()?, "no");
        Ok(())
    }
    #[test]
    fn restored_queue_never_steals_drafts_or_answers_a_prompt()
    -> Result<(), Box<dyn std::error::Error>> {
        use event::KeyCode;
        let mut app = app()?;
        app.queue.push_back("retained".into());
        app.input.text = "draft".into();
        assert!(!app.restored_queue_key(KeyCode::Tab.into())?);
        assert!(!app.restored_queue_key(KeyCode::Esc.into())?);
        app.input.text.clear();
        let (reply, rx) = std::sync::mpsc::channel();
        app.prompt = Some(Prompt {
            approval: true,
            decision: None,
            reply,
            saved: Editor::default(),
        });
        assert!(!app.restored_queue_key(KeyCode::Tab.into())?);
        assert!(!app.restored_queue_key(KeyCode::Enter.into())?);
        assert!(rx.try_recv().is_err());
        app.prompt = None;
        assert_eq!(app.queue.len(), 1);
        assert!(app.restored_queue_key(KeyCode::Esc.into())?);
        assert!(app.queue.is_empty());
        Ok(())
    }

    #[test]
    fn cancellation_never_leaks_a_late_submission_into_the_next_run()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut app = app()?;
        let control = ievolve_runtime::Control::default();
        control.cancel();
        app.queue.push_back("late".into());
        assert!(app.next_goal(&control, Ok(())).is_none());
        assert!(
            app.next_goal(&ievolve_runtime::Control::default(), Ok(()))
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn an_unavailable_model_stops_queued_and_in_flight_messages()
    -> Result<(), Box<dyn std::error::Error>> {
        for code in ["model_unavailable", "ollama_unavailable", "model_not_found"] {
            let mut app = app()?;
            let control = ievolve_runtime::Control::default();
            control.steer("follow up".into());
            app.queue.push_back("queued".into());
            assert_eq!(app.next_goal(&control, Err(code.into())), None);
            assert!(app.queue.is_empty());
            assert!(control.take_pending().is_empty());
            assert!(
                app.chat
                    .lines
                    .iter()
                    .filter_map(transcript::Entry::as_line)
                    .collect::<Vec<_>>()
                    .join("")
                    .contains(code)
            );
            assert!(
                app.chat
                    .lines
                    .iter()
                    .filter_map(transcript::Entry::as_line)
                    .collect::<Vec<_>>()
                    .join("")
                    .contains("Stopped")
            );
        }
        Ok(())
    }

    #[test]
    fn model_listing_and_invalid_changes_never_replace_the_selected_model()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut app = app()?;
        assert_eq!(app.options.selection, Some(Selection::default()));
        app.handle(Intent::Models)?;
        let list = app
            .chat
            .lines
            .iter()
            .filter_map(transcript::Entry::as_line)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(PROFILES.iter().all(|p| list.contains(p.name)));
        assert!(list.contains("search_replace"));
        assert!(list.contains("images"));
        assert!(list.contains("tools"));
        assert!(
            app.handle(Intent::Model("qwen3:1.7b".into(), Some("medium".into())))
                .is_err()
        );
        assert_eq!(app.options.selection, Some(Selection::default()));
        app.watch = true;
        assert!(
            app.handle(Intent::Model("qwen3:1.7b".into(), None))
                .is_err()
        );
        assert_eq!(app.options.selection, Some(Selection::default()));
        app.watch = false;
        app.handle(Intent::Model("qwen3:1.7b".into(), None))?;
        assert_eq!(app.options.selection, Some(select("qwen3:1.7b", None)?));
        Ok(())
    }
}
