use super::invalid;
use ievolve_core::{BoxFut, Effect, RetrySafety, RunError, Tool, ToolCall, ToolOutput, ToolSpec};
use serde::Deserialize;
use serde_json::{Value, json, value::to_raw_value};
use std::sync::Arc;

#[derive(Debug, PartialEq, Eq)]
pub enum TerminalAction {
    Shell { command: String, background: bool },
    Read { id: String },
    Send { id: String, input: String },
    Stop { id: String },
}

pub trait Terminal: Send + Sync {
    fn perform(&self, call: &ToolCall, action: TerminalAction) -> Result<ToolOutput, RunError>;
}

struct TerminalTool {
    spec: ToolSpec,
    service: Arc<dyn Terminal>,
}

impl TerminalTool {
    fn parse(&self, call: &ToolCall) -> Result<TerminalAction, RunError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Shell {
            command: String,
            background: bool,
        }

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Process {
            action: String,
            id: String,
            input: String,
        }

        let raw = call.arguments.get();
        if call.name != self.spec.name
            || call.call_id.trim().is_empty()
            || call.call_id.len() > 256
            || call.call_id.chars().any(char::is_control)
            || raw.len() > 32768
            || !raw.trim_start().starts_with('{')
        {
            return Err(invalid());
        }
        match self.spec.name.as_str() {
            "shell" => {
                let Shell {
                    command,
                    background,
                } = serde_json::from_str(raw).map_err(|_| invalid())?;
                if command.trim().is_empty() || command.len() > 4096 || command.contains('\0') {
                    return Err(invalid());
                }
                Ok(TerminalAction::Shell {
                    command,
                    background,
                })
            }
            "process" => {
                let Process { action, id, input } =
                    serde_json::from_str(raw).map_err(|_| invalid())?;
                if id.is_empty()
                    || id.len() > 64
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                {
                    return Err(invalid());
                }
                match action.as_str() {
                    "read" if input.is_empty() => Ok(TerminalAction::Read { id }),
                    "stop" if input.is_empty() => Ok(TerminalAction::Stop { id }),
                    "send" if !input.is_empty() && input.len() <= 4096 && !input.contains('\0') => {
                        Ok(TerminalAction::Send { id, input })
                    }
                    _ => Err(invalid()),
                }
            }
            _ => Err(invalid()),
        }
    }
}

impl Tool for TerminalTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn effects(&self, call: &ToolCall) -> Result<Vec<Effect>, RunError> {
        self.parse(call)?;
        // The command and anything it starts require approval for local execution.
        Ok(vec![Effect::Unknown])
    }

    fn run<'a>(&'a self, call: &'a ToolCall) -> BoxFut<'a, Result<ToolOutput, RunError>> {
        Box::pin(async move {
            let action = self.parse(call)?;
            let service = self.service.clone();
            let call = call.clone();
            let failed = || RunError {
                code: "tool_worker_failed".into(),
            };
            let runtime = tokio::runtime::Handle::try_current().map_err(|_| failed())?;
            runtime
                .spawn_blocking(ievolve_core::CallMetrics::carry(move || {
                    service.perform(&call, action)
                }))
                .await
                .map_err(|_| failed())?
        })
    }
}

/// Tool registration order and definitions stay fixed throughout the conversation.
pub fn terminal(service: Arc<dyn Terminal>) -> Result<Vec<Arc<dyn Tool>>, RunError> {
    terminal_for(service, false, ievolve_core::CheckShell::PosixSh)
}

pub fn writable_terminal(service: Arc<dyn Terminal>) -> Result<Vec<Arc<dyn Tool>>, RunError> {
    terminal_for(service, true, ievolve_core::CheckShell::PosixSh)
}

/// Preserve the POSIX tool bytes for old transcripts and advertise the
/// concrete interpreter for new native Windows sessions.
pub fn terminal_for(
    service: Arc<dyn Terminal>,
    writable: bool,
    shell: ievolve_core::CheckShell,
) -> Result<Vec<Arc<dyn Tool>>, RunError> {
    let description = if writable {
        "Run a local command with the user's file and network access (up to 4096 UTF-8 bytes). Foreground changes are staged in a working copy and applied subject to policy. Plan mode discards changes. Background commands discard staged changes and return an ID for process."
    } else {
        "Run a local command with the user's file and network access (up to 4096 UTF-8 bytes) on a disposable snapshot of permitted project text. Set background to true to get an ID for process."
    };
    match shell {
        ievolve_core::CheckShell::PosixSh => register(service, description),
        ievolve_core::CheckShell::PowerShell => register(
            service,
            &format!(
                "{}{description}",
                ievolve_core::NativeTools::POWERSHELL_PREFIX
            ),
        ),
    }
}

fn register(service: Arc<dyn Terminal>, shell: &str) -> Result<Vec<Arc<dyn Tool>>, RunError> {
    let tool = |name: &str,
                description: &str,
                properties: Value,
                required: &[&str]|
     -> Result<Arc<dyn Tool>, RunError> {
        let parameters = to_raw_value(&json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        }))
        .map_err(|_| invalid())?;
        Ok(Arc::new(TerminalTool {
            service: service.clone(),
            spec: ToolSpec {
                name: name.into(),
                description: description.into(),
                parameters,
                retry: RetrySafety::CheckFirst,
            },
        }))
    };
    Ok(vec![
        tool(
            "shell",
            shell,
            json!({"command":{"type":"string"},"background":{"type":"boolean"}}),
            &["command", "background"],
        )?,
        tool(
            "process",
            "Read new output, send input, or stop a background command by its returned ID. Use empty input for read and stop. For send, supply 1 to 4096 UTF-8 bytes including any newline.",
            json!({"action":{"type":"string","enum":["read","send","stop"]},"id":{"type":"string"},"input":{"type":"string"}}),
            &["action", "id", "input"],
        )?,
    ])
}
