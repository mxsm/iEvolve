//! Interactive terminal client of the runtime.
mod input;
mod transcript;
mod view;
mod worker;
use crossterm::{
    event::{self, DisableBracketedPaste, EnableBracketedPaste, Event},
    execute,
};
use ievolve_core::AgentEvent;
use ievolve_runtime::{CloudAccess, Limits, PermissionMode};
use input::{Editor, Intent};
use std::{
    collections::VecDeque,
    io::{self, IsTerminal},
    path::PathBuf,
    sync::mpsc::{Sender, TryRecvError},
    time::Duration,
};
use transcript::Transcript;
use worker::{Notice, Run, Worker};

pub struct Options {
    pub project: PathBuf,
    pub id: Option<String>,
    pub mode: PermissionMode,
    pub limits: Limits,
    pub record: Option<PathBuf>,
}

struct Prompt {
    saved: Editor,
    approval: bool,
    reply: Sender<String>,
}

struct App {
    options: Options,
    client: CloudAccess,
    watch: bool,
    worker: Option<Worker>,
    chat: Transcript,
    input: Editor,
    prompt: Option<Prompt>,
    queue: VecDeque<String>,
    scroll: usize,
}

impl App {
    fn open(client: CloudAccess, options: Options) -> Result<Self, String> {
        let mut app = Self {
            client,
            options,
            watch: false,
            worker: None,
            chat: Default::default(),
            input: Default::default(),
            prompt: None,
            queue: Default::default(),
            scroll: 0,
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
                app.chat.apply(update.event);
            }
            if app.watch {
                app.worker = Some(Worker::watch(app.client.follow(project, id, after)));
            }
        }
        Ok(app)
    }

    fn send(&mut self, goal: String) -> Result<(), String> {
        let project = self.options.project.clone();
        if self.options.id.is_none() {
            let (owner, id) = self.client.claim(&project, None).map_err(|e| e.code)?;
            self.client = owner;
            self.options.id = Some(id);
        }
        let id = self.options.id.clone().ok_or("session_missing")?;
        self.chat.pending_goal = Some(goal.clone());
        self.worker = Some(Worker::start(Run {
            client: self.client.clone(),
            project,
            id,
            mode: self.options.mode,
            goal,
            limits: self.options.limits,
            record: self.options.record.take(),
        }));
        Ok(())
    }

    fn show_error(&mut self, code: &str) {
        self.chat.push(match code {
            "project_consent_required" => {
                "Error  Run ievolve egress allow openai in this project first.".into()
            }
            "credential_unavailable" => {
                "Error  Import a credential with ievolve auth openai --from-file <path>.".into()
            }
            "interrupted" => "Stopped  Completed work was kept.".into(),
            _ => format!("Error  {code}"),
        });
    }

    fn handle(&mut self, intent: Intent) -> Result<(), String> {
        match intent {
            Intent::Quit | Intent::None => {}
            Intent::Scroll(n) => {
                self.scroll = self.scroll.saturating_add_signed(n);
                return Ok(());
            }
            Intent::Send(goal) => self.send(goal)?,
            Intent::Queue(goal) => self.queue.push_back(goal),
            Intent::Steer(text) => {
                if let Some(worker) = &self.worker {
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
                self.queue.clear();
            }
            Intent::Answer(text) => {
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
            }
            Intent::Compact => {
                let id = self.options.id.as_deref().ok_or("session_missing")?;
                let summary = self
                    .client
                    .compact(&self.options.project, id, self.options.mode)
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
                self.chat = Transcript::default();
                self.chat.push(
                    "Fork  New project. Grant access separately before sending a message.".into(),
                );
            }
            Intent::Invalid => self
                .chat
                .push("Use /compact, /undo N or /fork N [new-directory] when idle.".into()),
        }
        self.scroll = 0;
        Ok(())
    }

    fn finish(&mut self, result: Result<(), String>) {
        let Some(worker) = self.worker.take() else {
            return;
        };
        if let Some(prompt) = self.prompt.take() {
            self.input = prompt.saved;
        }
        self.chat.pending_goal = None;
        if let Err(e) = result {
            self.show_error(&e);
        }
        if self.watch || worker.control.cancelled() {
            return;
        }
        // Enter may race the final provider reply. Preserve that message
        // ahead of Tab submissions even if the run has just finished.
        for pending in worker.control.take_pending().into_iter().rev() {
            self.queue.push_front(pending);
        }
        drop(worker);
        if let Some(goal) = self.queue.pop_front()
            && let Err(code) = self.send(goal)
        {
            self.show_error(&code);
        }
    }

    fn drain(&mut self) {
        while let Some(worker) = &self.worker {
            match worker.rx.try_recv() {
                Ok(Notice::Output(u)) => self.chat.apply(u.event),
                Ok(Notice::Prompt { approval, reply }) => {
                    if !worker.control.cancelled() {
                        self.prompt = Some(Prompt {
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
    }

    fn status(&self) -> &'static str {
        if self.watch {
            "watch"
        } else if self.prompt.is_some() {
            "approval"
        } else if let Some(w) = &self.worker {
            if w.control.cancelled() {
                "stopping"
            } else {
                "running"
            }
        } else {
            "ready"
        }
    }

    fn screen(&mut self, terminal: &mut ratatui::DefaultTerminal) -> io::Result<()> {
        loop {
            self.drain();
            let mode = match self.options.mode {
                PermissionMode::ReadOnly => "read-only",
                PermissionMode::Ask => "ask",
                PermissionMode::Auto => "auto",
            };
            let jobs = self
                .worker
                .as_ref()
                .map(|w| w.control.jobs())
                .unwrap_or_default();
            let path = self.options.project.to_string_lossy();
            let project = path.strip_prefix(r"\\?\").unwrap_or(&path);
            terminal.draw(|frame| {
                view::draw(
                    frame,
                    view::View {
                        project,
                        session: self.options.id.as_deref(),
                        mode,
                        status: self.status(),
                        lines: &self.chat.lines,
                        input: &self.input.text,
                        cursor: self.input.cursor,
                        jobs: &jobs,
                        queued: self.queue.len(),
                        prompt: self.prompt.as_ref().map(|p| {
                            if p.approval {
                                "Approval · type yes to allow"
                            } else {
                                "Question · enter an answer"
                            }
                        }),
                        scroll: self.scroll,
                    },
                );
            })?;
            if !event::poll(Duration::from_millis(25))? {
                continue;
            }
            match event::read()? {
                Event::Key(key) => {
                    let intent = self.input.key(
                        key,
                        self.worker.is_some(),
                        self.prompt.is_some(),
                        self.watch,
                    );
                    if intent == Intent::Quit {
                        return Ok(());
                    }
                    if let Err(code) = self.handle(intent) {
                        self.show_error(&code);
                    }
                }
                // Pasted text can never submit, approve or dismiss a prompt.
                Event::Paste(s) if self.prompt.is_none() && !self.watch => {
                    let text = s
                        .replace(['\n', '\r', '\t'], " ")
                        .replace(char::is_control, "");
                    self.input.text.insert_str(self.input.cursor, &text);
                    self.input.cursor += text.len();
                }
                _ => {}
            }
        }
    }
}

pub fn open(client: CloudAccess, options: Options) -> Result<(), Box<dyn std::error::Error>> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("An interactive terminal is required.".into());
    }
    let mut app = App::open(client, options)?;
    let mut terminal = ratatui::try_init()?;
    let result =
        execute!(io::stdout(), EnableBracketedPaste).and_then(|_| app.screen(&mut terminal));
    let disable = execute!(io::stdout(), DisableBracketedPaste);
    let restore = ratatui::try_restore();
    result?;
    disable?;
    Ok(restore?)
}
