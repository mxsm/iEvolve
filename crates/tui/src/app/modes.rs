//! Permission modes and plans.
use super::{App, Sandbox};
use crate::display;
use ievolve_runtime::{Fault, PermissionMode, PlanState, SessionMode};
use std::sync::mpsc::TryRecvError;

/// What continues once the sandbox is known to work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Next {
    /// The user asked for automatic mode by name.
    Command,
    /// The user is going through the modes.
    Mode,
    /// Work on an accepted plan starts.
    Plan,
    /// Setup only says whether it works. The mode stays.
    Report,
}

impl App {
    /// A session that was planning goes on planning until the user approves the
    /// plan or chooses another mode.
    pub(super) fn resume_plan(&mut self) -> Result<(), String> {
        self.refresh_plan()?;
        if self.plan != PlanState::None {
            if self.options.launch.plan.is_none() {
                self.options.launch.choose(SessionMode::Plan);
            }
            self.explain_plan();
        }
        Ok(())
    }

    pub(super) fn refresh_plan(&mut self) -> Result<(), String> {
        let id = self.options.id.as_deref().ok_or("session_missing")?;
        self.plan = self
            .client
            .plan_state(&self.options.project, id)
            .map_err(|e| e.code)?;
        Ok(())
    }

    pub(super) fn explain_plan(&mut self) {
        match self.plan {
            PlanState::None => {}
            PlanState::Drafting => self.chat.push_localized(
                "Plan",
                "This session is planning. Send a message to continue, or use /permissions ask to stop planning.".into(),
                "此会话正在制定计划。可以继续发送消息，或用 /permissions ask 退出计划模式。".into(),
            ),
            PlanState::Proposed(_) => self.chat.push_localized(
                "Plan",
                "The plan is ready. Use /plan approve to read it again and start work, or send a message to change it.".into(),
                "计划已写好。用 /plan approve 核对并开始执行，或发送消息继续修改。".into(),
            ),
        }
    }

    /// Go on to the next mode. The status shows it, so the conversation stays
    /// as it is.
    pub(super) fn next_mode(&mut self) {
        // Do not wait for the sandbox if the user is already past auto mode.
        let now = if matches!(self.sandbox, Sandbox::Checking(_, Next::Mode)) {
            self.sandbox = Sandbox::Unknown;
            SessionMode::Auto
        } else {
            self.options.launch.session_mode()
        };
        let modes = SessionMode::ALL;
        let at = modes.iter().position(|mode| *mode == now);
        match modes[at.map_or(0, |at| (at + 1) % modes.len())] {
            SessionMode::Auto => self.automatic(Next::Mode),
            mode => self.options.launch.choose(mode),
        }
    }

    /// Choose automatic mode once the sandbox is known to work.
    pub(super) fn automatic(&mut self, next: Next) {
        match self.sandbox {
            Sandbox::Ready => self.sandbox_ready(next),
            // The reason is already in the conversation.
            Sandbox::Broken if next == Next::Mode => {
                self.options.launch.choose(SessionMode::Plan);
            }
            _ => {
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || tx.send(ievolve_runtime::sandbox_fault()));
                self.sandbox = Sandbox::Checking(rx, next);
            }
        }
    }

    fn sandbox_ready(&mut self, next: Next) {
        self.sandbox = Sandbox::Ready;
        match next {
            Next::Command => self.choose_mode(SessionMode::Auto),
            Next::Mode => self.options.launch.choose(SessionMode::Auto),
            Next::Report => self.chat.push_localized(
                "Setup",
                "The sandbox works. /permissions auto lets commands and edits run without asking."
                    .into(),
                "沙箱可以使用。/permissions auto 可以让命令和修改不再逐次询问。".into(),
            ),
            Next::Plan => {
                if let Err(code) = self.start_plan(PermissionMode::Auto) {
                    self.show_error(&code);
                }
            }
        }
    }

    /// Choose the mode for the next message. A running task keeps its own.
    pub(super) fn choose_mode(&mut self, mode: SessionMode) {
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

    /// Finish a change to automatic mode once the check has a result.
    pub(super) fn sandbox_checked(&mut self) -> bool {
        if matches!(self.sandbox, Sandbox::Inspecting(_)) {
            return self.inspection_done();
        }
        let Sandbox::Checking(result, next) = &self.sandbox else {
            return false;
        };
        let next = *next;
        let fault = match result.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Some(Fault::Inconclusive),
            Ok(fault) => fault,
        };
        let Some(fault) = fault else {
            self.sandbox_ready(next);
            return true;
        };
        self.sandbox = Sandbox::Broken;
        if next == Next::Mode {
            self.options.launch.choose(SessionMode::Plan);
        }
        if next == Next::Report {
            let (en, zh) = display::sandbox_fault(fault);
            self.chat.push_localized(
                "Setup",
                format!(
                    "Commands cannot run yet. {en} You can read files or use /permissions ask to review one text edit at a time."
                ),
                format!("还不能运行命令。{zh}仍可读取文件，也可以用 /permissions ask 逐次审批文本修改。"),
            );
            return true;
        }
        self.auto_unavailable(fault);
        if next == Next::Plan {
            self.options.launch.mode = PermissionMode::Ask;
            self.offer_plan();
        }
        true
    }

    pub(super) fn auto_unavailable(&mut self, fault: Fault) {
        let (en, zh) = display::sandbox_fault(fault);
        let mode = self.options.launch.session_mode().name();
        self.chat.push_localized(
            "Permissions",
            format!("Auto mode is unavailable. {en} Still in {mode} mode."),
            format!("不能使用 auto 模式。{zh}仍为 {mode} 模式。"),
        );
    }

    pub(super) fn change_mode(&mut self, mode: Option<SessionMode>) {
        // A newer choice replaces one that still waits for the sandbox.
        if mode.is_some() && self.sandbox.pending() {
            self.sandbox = Sandbox::Unknown;
        }
        match mode {
            Some(SessionMode::Auto) => self.automatic(Next::Command),
            Some(mode) => self.choose_mode(mode),
            None => self.open_modes(),
        }
    }

    /// The mode of the running message, and the next one if it differs.
    pub(super) fn mode_label(&self) -> String {
        let next = self.options.launch.session_mode().name();
        match self.turn.map(SessionMode::name) {
            Some(now) if now != next => format!("{now} → {next}"),
            _ => next.into(),
        }
    }
}
