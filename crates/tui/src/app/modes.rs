//! Permission modes and plans.
use super::{App, Sandbox};
use crate::display;
use ievolve_runtime::{Fault, PlanState, SessionMode};
use std::sync::mpsc::TryRecvError;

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
                "The plan is ready. Use /plan approve to review it and start work, or send a message to change it.".into(),
                "计划已写好。用 /plan approve 核对并开始执行，或发送消息继续修改。".into(),
            ),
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

    pub(super) fn check_sandbox(&mut self) {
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
    pub(super) fn sandbox_checked(&mut self) -> bool {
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

    /// The mode of the running message, and the next one if it differs.
    pub(super) fn mode_label(&self) -> String {
        let next = self.options.launch.session_mode().name();
        match self.turn.map(SessionMode::name) {
            Some(now) if now != next => format!("{now} → {next}"),
            _ => next.into(),
        }
    }
}
