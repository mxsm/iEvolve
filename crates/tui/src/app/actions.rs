//! What each key or command does.
use super::{
    App, Page,
    choices::{Asked, Picker},
    session::{Request, WRITE_INSTRUCTIONS},
};
use crate::{command::Intent, history::Transcript, packs, worker::Worker};
use ievolve_core::AgentEvent;
use ievolve_runtime::{Picture, PlanState, SessionMode, Submission, select};

impl App {
    pub(super) fn images_supported(&self) -> Result<(), String> {
        let selection = self.options.selection.clone().unwrap_or_default();
        if !ievolve_runtime::profile(&selection.model)
            .map_err(|e| e.code)?
            .images
        {
            return Err("images_unsupported".into());
        }
        Ok(())
    }

    pub(super) fn memory(&mut self, command: &str) -> Result<(), String> {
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
            let id = check.id();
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

    pub(super) fn attach(
        &mut self,
        read: impl FnOnce() -> Result<Picture, String>,
    ) -> Result<(), String> {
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

    pub(super) fn handle(&mut self, intent: Intent) -> Result<(), String> {
        if !matches!(intent, Intent::Memory(_) | Intent::None | Intent::Scroll(_)) {
            self.deletion = None;
        }
        let (intent, pasted) = match intent {
            Intent::Outside(inner) => (*inner, true),
            other => (other, false),
        };
        if self.reviewing() && !matches!(intent, Intent::None | Intent::Scroll(_) | Intent::Stop) {
            return Err("review_in_progress".into());
        }
        if !self.pictures.is_empty()
            && !matches!(
                intent,
                Intent::ClearDraft
                    | Intent::Send(_)
                    | Intent::None
                    | Intent::Scroll(_)
                    | Intent::PasteImage
                    | Intent::Previous
                    | Intent::Next
                    | Intent::Search
                    | Intent::NextMode
                    | Intent::Shortcuts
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
            Intent::Changes => {
                self.page = Some(Page::Changes(crate::changes::Changes::open(
                    &self.client,
                    self.options.project.clone(),
                    self.options.id.clone(),
                )));
            }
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
            Intent::Models if self.watch || self.worker.is_some() => {
                return Err("session_busy".into());
            }
            Intent::Models => self.open_models(),
            Intent::NextMode => self.next_mode(),
            Intent::Shortcuts => self.picker = Some(Picker::Shortcuts(0)),
            Intent::Help => self.picker = Some(Picker::Help(0)),
            Intent::Status => self.show_status(),
            Intent::Sandbox => self.inspect_sandbox(),
            Intent::Copy => self.copy_reply()?,
            Intent::Servers => self.show_servers(),
            Intent::SignIn => self.sign_in(),
            Intent::SignOut => self.sign_out()?,
            Intent::Fresh(clear) => self.ask_for(Request::Fresh(clear)),
            Intent::Resume => self.ask_for(Request::Resume),
            Intent::Layout => self.ask_for(Request::Layout),
            Intent::Exit => self.ask_for(Request::Exit),
            Intent::Busy => return Err("task_running".into()),
            Intent::Command(command) => self.send(format!("!{command}"), pasted)?,
            Intent::Init => {
                self.can_write_instructions()?;
                let goal = WRITE_INSTRUCTIONS.to_owned();
                return self.handle(if self.worker.is_some() {
                    Intent::Queue(goal)
                } else {
                    Intent::Send(goal)
                });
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
                let PlanState::Proposed(plan) = &self.plan else {
                    return Err("no_pending_plan".into());
                };
                self.chat.push(format!("Plan  {plan}"));
                self.offer_plan();
            }
            Intent::Model(name, effort) => {
                let selection = select(&name, effort.as_deref()).map_err(|e| e.code)?;
                self.change_model(selection)?;
            }
            // The event loop handles these.
            Intent::None | Intent::Interrupt | Intent::Leave | Intent::OpenEditor => return Ok(()),
            Intent::GoBack => return self.go_back(std::time::Instant::now()),
            Intent::Previous => {
                // An idle interface sleeps, so the result can still wait.
                self.recall.poll();
                self.recall.previous(&mut self.input);
            }
            Intent::Next => self.recall.next(&mut self.input),
            Intent::Search => self.recall.start_search(&mut self.input),
            Intent::Scroll(n) => {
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
                    if let Asked::Approval(_, reply) = prompt.asked {
                        // The task may have ended already.
                        let _ = reply.send(ievolve_runtime::ApprovalReply::Stop);
                    }
                }
                if !self.queue.is_empty() {
                    self.queue.clear();
                    self.save_queue()?;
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
            Intent::Invalid => self.chat.push_localized(
                "Notice",
                "This is not a command, or the text after it does not fit. /help lists all commands.".into(),
                "没有这个命令，或后面的内容不对。/help 列出所有命令。".into(),
            ),
        }
        self.scroll = 0;
        Ok(())
    }
}
