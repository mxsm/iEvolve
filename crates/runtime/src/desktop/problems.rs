//! Only authenticated failures can supply recovery actions. Provider text stays outside the UI.
use super::{Desktop, SessionPages, SessionProblem, Status, TaskRemedy};
use std::path::Path;

pub(super) fn public_code(code: &str) -> &'static str {
    match code {
        "rate_limit" => "rate_limit",
        "insufficient_quota" => "insufficient_quota",
        "invalid_api_key" | "credential_unavailable" => "invalid_api_key",
        "provider_busy" => "provider_busy",
        "ollama_unavailable" | "model_unavailable" | "local_model_required" => {
            "local_model_required"
        }
        "command_tools_unavailable" | "command_unavailable" | "no_commands" => {
            "command_unavailable"
        }
        "interrupted" => "interrupted",
        "project_consent_required" => "project_consent_required",
        "original_model_unknown" | "new_session_required" => "original_model_unknown",
        "time_limit" => "time_limit",
        "unknown_price" | "price_overflow" => "unknown_price",
        "context_limit" | "image_context_limit" => "context_limit",
        "token_limit" | "cost_limit" | "turn_limit" | "budget_exhausted" => "budget_exhausted",
        "disk_low" => "disk_low",
        "recovery_required" => "recovery_required",
        "worker_stopped" => "worker_stopped",
        "worker_unavailable" => "worker_unavailable",
        "publish_conflict" | "publication_incomplete" => "publish_conflict",
        _ => "task_stopped",
    }
}

impl Desktop {
    pub(super) fn problem(
        &self,
        path: &Path,
        pages: &SessionPages,
        status: Status,
    ) -> Option<SessionProblem> {
        let history = &pages.transcript;
        let code = match status {
            Status::Term => "terminal",
            Status::Now | Status::Ask => return None,
            _ => public_code(history.failure.as_deref()?),
        };
        let mut problem = SessionProblem {
            code: code.into(),
            choices: Vec::new(),
            remaining: None,
        };
        if code == "worker_stopped" {
            if let Some(receipt) = &history.receipt
                && let Some(balance) = self.access.worker_balance(path, receipt)
            {
                if balance.seconds > 0 && balance.turns > 0 && balance.tokens > 0 {
                    problem.choices.push(TaskRemedy::Continue);
                }
                problem
                    .choices
                    .extend([TaskRemedy::Restart, TaskRemedy::Discard]);
                problem.remaining = Some(balance);
            }
        } else if history.scope.is_some()
            && history
                .inputs
                .last()
                .is_some_and(|(_, s)| !s.text.contains("[REDACTED]"))
            && matches!(
                code,
                "insufficient_quota"
                    | "invalid_api_key"
                    | "rate_limit"
                    | "provider_busy"
                    | "local_model_required"
                    | "command_unavailable"
                    | "disk_low"
                    | "time_limit"
                    | "project_consent_required"
            )
        {
            problem.choices.push(TaskRemedy::Retry);
        }
        Some(problem)
    }
}

impl super::conversation::Tasks {
    pub(super) fn prerequisites(
        &self,
        access: &crate::CloudAccess,
        path: &Path,
        ask: bool,
    ) -> Result<(), crate::Refusal> {
        let local = access.selection.as_ref().is_some_and(|s| s.local());
        if local {
            #[cfg(test)]
            if self.missing_local {
                return Err(super::client::refused("local_model_required"));
            }
            if !ievolve_netproxy::model::local_ready(|host| host == "127.0.0.1") {
                return Err(super::client::refused("local_model_required"));
            }
        }
        if ask {
            let denied = || super::client::refused("command_unavailable");
            let tools = access.tool_folders(path).map_err(|_| denied())?;
            if !tools.is_empty()
                && !ievolve_commands::unusable_tools(&tools)
                    .map_err(|_| denied())?
                    .is_empty()
            {
                return Err(denied());
            }
        }
        Ok(())
    }
    pub(super) fn space(
        &self,
        access: &crate::CloudAccess,
        path: &Path,
    ) -> Result<(), crate::Refusal> {
        // Keep headroom for the current project and one disposable copy.
        const MINIMUM: u64 = 128 * 1024 * 1024;
        let temp = std::env::temp_dir();
        for volume in [path, access.consent.config_root(), temp.as_path()] {
            let free = fs4::available_space(volume)
                .map_err(|_| super::client::refused("storage_unavailable"))?;
            #[cfg(test)]
            let free = self.available.unwrap_or(free);
            if free < MINIMUM {
                return Err(super::client::refused("disk_low"));
            }
        }
        Ok(())
    }
}
#[cfg(test)]
impl Desktop {
    pub(crate) fn low_space(&mut self) {
        self.tasks.available = Some(1);
    }
    pub(crate) fn stop_local(&mut self) {
        self.tasks.missing_local = true;
    }
    pub(crate) fn short_turn(&mut self) {
        self.tasks.short_turn = true;
    }
}
