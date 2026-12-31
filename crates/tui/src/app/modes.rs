//! Permission modes and plans.
use super::App;
use ievolve_runtime::{PlanState, SessionMode};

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
        let now = self.options.launch.session_mode();
        let modes = SessionMode::ALL;
        let at = modes.iter().position(|mode| *mode == now);
        let next = modes[at.map_or(0, |at| (at + 1) % modes.len())];
        if next == SessionMode::Auto {
            self.choose_mode(next);
        } else {
            self.options.launch.choose(next);
        }
    }

    /// Choose the mode for the next message. A running task keeps its own.
    pub(super) fn choose_mode(&mut self, mode: SessionMode) {
        self.options.launch.choose(mode);
        let name = mode.name();
        if mode == SessionMode::Auto {
            self.chat.push_localized(
                "Permissions",
                "Local commands can access your files and network without prompting.".into(),
                "自动模式下，本机命令无需逐次确认即可访问你的文件和网络。".into(),
            );
        }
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

    pub(super) fn change_mode(&mut self, mode: Option<SessionMode>) {
        match mode {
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
