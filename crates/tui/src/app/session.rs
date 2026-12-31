//! Leaving a session for another one, and what the user can ask about it.
use super::{App, choices::Picker};
use crate::{
    Screen,
    history::{Entry, Transcript},
    keyboard::Keyboard,
    sessions,
    terminal::Surface,
};
use ievolve_runtime::{Allowed, SessionApprovals, SessionMode};
use std::{fmt::Write as _, io};

/// Something that needs the terminal itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Request {
    Exit,
    /// Start another session, and optionally clear the screen.
    Fresh(bool),
    Resume,
    Layout,
}

/// What the user can write to have project instructions. The start of it is
/// also the title of the session.
pub(crate) const WRITE_INSTRUCTIONS: &str = "Write AGENTS.md for this project. \
Read the README, the build files and the most important sources first. Describe \
how to build, test and run the project, how the code is organized, and rules \
that somebody could not guess from the code. Keep it under 60 lines and leave \
out generic advice. If AGENTS.md or CLAUDE.md exists, read it, keep what is \
still correct and change only what is wrong or missing.";

/// How the conversation shows a message. The complete text of `/init` helps
/// only the model.
pub(super) fn shown(goal: &str) -> &str {
    if goal == WRITE_INSTRUCTIONS {
        "/init"
    } else {
        goal
    }
}

impl App {
    /// Return true to leave the interface.
    pub(super) fn perform(
        &mut self,
        request: Request,
        surface: &mut Surface,
        keyboard: &mut Keyboard,
    ) -> io::Result<bool> {
        match request {
            Request::Exit => return Ok(true),
            Request::Fresh(clear) => {
                self.fresh();
                surface.restart(clear)?;
            }
            Request::Resume => {
                surface.cover(true)?;
                let chosen = self.choose_session(surface, keyboard);
                surface.cover(false)?;
                match chosen? {
                    Ok(true) => surface.restart(false)?,
                    Ok(false) => {}
                    Err(code) => self.show_error(&code),
                }
            }
            Request::Layout => self.change_layout(surface)?,
        }
        Ok(false)
    }

    /// Keep the settings of the interface and forget the session.
    pub(super) fn fresh(&mut self) {
        let before = self.farewell();
        let selection = self.options.selection.clone().unwrap_or_default();
        self.client = self.client.clone().released().with_model(selection);
        self.options.id = None;
        self.chat = Transcript::default();
        self.approvals = SessionApprovals::default();
        self.plan = ievolve_runtime::PlanState::None;
        // Saved messages stay with their session.
        self.queue.clear();
        self.scroll = 0;
        self.page = None;
        if let Some(before) = before {
            self.chat.push(format!("Notice  {before}"));
        }
    }

    fn choose_session(
        &mut self,
        surface: &mut Surface,
        keyboard: &mut Keyboard,
    ) -> io::Result<Result<bool, String>> {
        let project = self.options.project.clone();
        let mut stored = match self.client.stored_sessions(&project) {
            Ok(stored) => stored,
            Err(error) => return Ok(Err(error.code)),
        };
        stored.retain(|session| Some(&session.id) != self.options.id.as_ref());
        let rows = sessions::rows(self.client.clone(), stored.clone(), project);
        let display = self.options.display;
        let chosen = sessions::choose(surface, keyboard, display, rows)?;
        Ok(match chosen.and_then(|n| stored.get(n)) {
            Some(session) => self.switch(session.id.clone()).map(|()| true),
            None => Ok(false),
        })
    }

    /// Continue another session of this project. Without a success, this one
    /// stays open.
    fn switch(&mut self, id: String) -> Result<(), String> {
        let mut launch = self.options.launch.clone();
        // As on the command line, a resumed session starts read-only.
        launch.choose(SessionMode::ReadOnly);
        let options = crate::Options {
            display: self.options.display,
            project: self.options.project.clone(),
            id: Some(id),
            prompt: None,
            selection: None,
            launch,
            pictures: vec![],
            record: None,
        };
        let mut next = Self::open(self.client.clone(), options)?;
        if next.watch {
            return Err("session_busy".into());
        }
        next.recall = std::mem::take(&mut self.recall);
        next.clock.skip_intro();
        *self = next;
        Ok(())
    }

    fn change_layout(&mut self, surface: &mut Surface) -> io::Result<()> {
        let screen = match self.options.display.screen {
            Screen::Full => Screen::Scrollback,
            Screen::Scrollback => Screen::Full,
        };
        surface.close()?;
        *surface = Surface::open(screen)?;
        surface.restart(false)?;
        self.scroll = 0;
        if surface.refused() {
            self.options.display.screen = Screen::Full;
            self.explain_full_screen();
            return Ok(());
        }
        self.options.display.screen = screen;
        if let Err(error) = self.client.keep_history(screen == Screen::Scrollback) {
            self.show_error(&error.code);
        }
        match screen {
            Screen::Full => self.chat.push_localized(
                "Notice",
                "Using full screen from now on. /tui goes back.".into(),
                "以后都使用全屏。再次输入 /tui 可换回。".into(),
            ),
            Screen::Scrollback => self.chat.push_localized(
                "Notice",
                "Keeping the conversation in the history of the terminal from now on. /tui goes back.".into(),
                "以后都把对话保留在终端的滚动历史里。再次输入 /tui 可换回。".into(),
            ),
        }
        Ok(())
    }

    pub(super) fn show_status(&mut self) {
        let project = &self.options.project;
        let path = project.to_string_lossy();
        let path = path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned();
        let selection = self.options.selection.clone().unwrap_or_default();
        let ready = self.client.readiness(project);
        let mode = self.mode_label();
        let allowed = self.approvals.list().len();
        let used = self.chat.used;
        let checks = self.chat.lines.iter().rev().find_map(|entry| match entry {
            Entry::Acceptance(checks) if !checks.is_empty() => Some(checks.as_slice()),
            _ => None,
        });
        let text = |l: crate::Language| {
            let mut out = String::new();
            let mut row = |name: &str, value: String| {
                if !out.is_empty() {
                    out.push('\n');
                }
                let _ = write!(out, "{name}: {value}");
            };
            let session = self.options.id.clone();
            let none = l.text("not started", "还没有开始").to_owned();
            row(l.text("Session", "会话"), session.unwrap_or(none));
            row(l.text("Project", "项目"), path.clone());
            let place = if selection.local() {
                l.text("on this computer", "在本机运行")
            } else if selection.deepseek() {
                "DeepSeek"
            } else {
                "OpenAI"
            };
            row(
                l.text("Model", "模型"),
                format!("{} · {} · {place}", selection.model, selection.effort),
            );
            let count = match allowed {
                0 => String::new(),
                n => format!(
                    " · {} {n}",
                    l.text("allowed for this session:", "本次会话已允许："),
                ),
            };
            row(l.text("Permissions", "权限"), format!("{mode}{count}"));
            row(
                l.text("Commands", "命令"),
                l.text("Local user access", "以当前用户身份在本机运行")
                    .into(),
            );
            let access = if ready.allowed {
                l.text("allowed for this project", "本项目已授权")
            } else {
                l.text("not allowed for this project", "本项目未授权")
            };
            let key = match ready.key {
                Some(true) => l.text("key saved", "密钥已保存"),
                Some(false) => l.text("no key saved", "没有密钥"),
                None => l.text("the credential store is unavailable", "系统凭据库不可用"),
            };
            row("OpenAI", format!("{access} · {key}"));
            let cost = used.cost().map(|c| format!(" · {c}")).unwrap_or_default();
            row(
                l.text("Usage", "用量"),
                format!(
                    "{} {} · {} {}{cost}",
                    used.input,
                    l.text("tokens in", "输入词元"),
                    used.output,
                    l.text("out", "输出"),
                ),
            );
            let none = l.text("none known yet", "还没有").to_owned();
            let checks = checks.map_or(none, |checks| {
                let commands: Vec<_> = checks.iter().map(|c| c.command.as_str()).collect();
                commands.join(" · ")
            });
            row(l.text("Checks", "检查"), checks);
            out
        };
        let (en, zh) = (
            text(crate::Language::English),
            text(crate::Language::Chinese),
        );
        self.chat.push_localized("Status", en, zh);
    }

    pub(super) fn copy_reply(&mut self) -> Result<(), String> {
        let text = self.chat.last_reply().ok_or("no_reply")?;
        let failed = |_| "clipboard_unavailable";
        // Some systems drop the text together with the program's handle.
        let clipboard = match &mut self.clipboard {
            Some(clipboard) => clipboard,
            none => none.insert(arboard::Clipboard::new().map_err(failed)?),
        };
        clipboard.set_text(text).map_err(failed)?;
        self.chat.push_localized(
            "Notice",
            "The last reply is in the clipboard.".into(),
            "最后的答复已复制到剪贴板。".into(),
        );
        Ok(())
    }

    pub(super) fn show_servers(&mut self) {
        match self.client.mcp_servers(&self.options.project) {
            Ok(servers) if servers.is_empty() => self.chat.push_localized(
                "MCP",
                "This project has no .mcp.json with servers.".into(),
                "本项目的 .mcp.json 里还没有配置服务。".into(),
            ),
            Ok(servers) => self.picker = Some(Picker::Servers(servers, 0)),
            Err(reason) => self.chat.push_localized(
                "MCP",
                format!(".mcp.json cannot be used: {reason}"),
                format!("无法使用 .mcp.json：{reason}"),
            ),
        }
    }

    /// Ask again about something that the user allowed for this session.
    pub(super) fn revoke(&mut self, item: &Allowed) {
        self.approvals.revoke(item);
        let (Allowed::Command(name) | Allowed::File(name)) = item;
        let name = crate::list::one_row(name);
        self.chat.push_localized(
            "Permissions",
            format!("Asking again before: {name}"),
            format!("以后会重新询问：{name}"),
        );
    }

    pub(super) fn ask_for(&mut self, request: Request) {
        self.request = Some(request);
    }

    pub(super) fn can_write_instructions(&self) -> Result<(), String> {
        match self.options.launch.session_mode() {
            SessionMode::Ask | SessionMode::Auto => Ok(()),
            SessionMode::Plan | SessionMode::ReadOnly => Err("init_needs_writes".into()),
        }
    }
}
