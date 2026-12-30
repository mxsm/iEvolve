use super::{invalid, scan, staging};
use ievolve_core::{BoxFut, Effect, RetrySafety, RunError, Tool, ToolCall, ToolOutput, ToolSpec};
use serde::Deserialize;
use serde_json::{json, value::to_raw_value};
use std::sync::Arc;

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(untagged, deny_unknown_fields)]
pub enum Change {
    Edit {
        path: String,
        old_string: String,
        new_string: String,
    },
    Write {
        path: String,
        content: String,
    },
    Check {
        command: String,
    },
}

fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}

pub(super) fn target(path: String) -> Result<String, RunError> {
    let path = scan::relative(path)?;
    // Edits must not rewrite the rules that protect ignored files.
    if path.contains("[REDACTED]")
        || path
            .split('/')
            .any(|part| part.eq_ignore_ascii_case(".gitignore") || staging::excluded(part))
    {
        return Err(invalid());
    }
    Ok(path)
}

fn content(text: &str) -> Result<(), RunError> {
    if text.len() > scan::MAX_FILE
        || text.contains('\0')
        || text.contains("[REDACTED]")
        || staging::sensitive(text)
    {
        return Err(error("invalid_content"));
    }
    Ok(())
}

/// Replace the one place where `old` occurs, byte for byte.
pub fn replace_exact(text: &str, old: &str, new: &str) -> Result<String, RunError> {
    content(old)?;
    content(new)?;
    let start = text.find(old).ok_or_else(|| error("edit_no_match"))?;
    // Counting non-overlapping matches would miss "aa" in "aaa".
    if old.is_empty() || text.rfind(old) != Some(start) {
        return Err(error("edit_ambiguous"));
    }
    let mut after = text.to_owned();
    after.replace_range(start..start + old.len(), new);
    // A replacement can create a marker across the boundary of a match.
    content(&after)?;
    Ok(after)
}

/// Whether every line of a text ends with CRLF.
fn crlf(text: &str) -> bool {
    let lines = text.matches('\n').count();
    lines > 0 && lines == text.matches("\r\n").count()
}

impl Change {
    /// Check a complete external edit against the same path and content rules.
    pub fn validate_write(path: &str, text: &str) -> Result<(), RunError> {
        if target(path.to_owned())? != path {
            return Err(invalid());
        }
        content(text)
    }

    /// Prepare the exact proposed bytes for authorization, without writing.
    /// In a file that uses CRLF throughout, an edit may write its lines with LF.
    pub fn replacement(&self, before: Option<&[u8]>) -> Result<Vec<u8>, RunError> {
        let after = match self {
            Self::Edit {
                old_string,
                new_string,
                ..
            } => {
                let before = before.ok_or_else(|| error("edit_no_match"))?;
                let text = std::str::from_utf8(before).map_err(|_| error("invalid_content"))?;
                if crlf(text) {
                    // `read` does not show line endings, so a model writes LF.
                    let ending = |s: &str| s.replace("\r\n", "\n").replace('\n', "\r\n");
                    replace_exact(text, &ending(old_string), &ending(new_string))?
                } else {
                    replace_exact(text, old_string, new_string)?
                }
            }
            Self::Write { content, .. } => content.clone(),
            Self::Check { .. } => return Err(invalid()),
        };
        content(&after)?;
        Ok(after.into_bytes())
    }
}

pub trait Editor: Send + Sync {
    fn perform(&self, call: &ToolCall, action: Change) -> Result<ToolOutput, RunError>;
}

struct EditingTool {
    spec: ToolSpec,
    service: Arc<dyn Editor>,
}

impl EditingTool {
    fn parse(&self, call: &ToolCall) -> Result<Change, RunError> {
        let raw = call.arguments.get();
        if call.name != self.spec.name
            || call.call_id.trim().is_empty()
            || call.call_id.len() > 256
            || call.call_id.chars().any(char::is_control)
            || raw.len() > 2 * scan::MAX_FILE + 8192
            || !raw.trim_start().starts_with('{')
        {
            return Err(invalid());
        }
        let mut action: Change = serde_json::from_str(raw).map_err(|_| invalid())?;
        match (call.name.as_str(), &mut action) {
            (
                "edit",
                Change::Edit {
                    path,
                    old_string,
                    new_string,
                },
            ) if !old_string.is_empty() => {
                *path = target(std::mem::take(path))?;
                content(old_string)?;
                content(new_string)?;
            }
            (
                "write",
                Change::Write {
                    path,
                    content: body,
                },
            ) => {
                *path = target(std::mem::take(path))?;
                content(body)?;
            }
            ("run_check", Change::Check { command })
                if !command.trim().is_empty()
                    && command.len() <= 4096
                    && !command.contains('\0')
                    && !command.contains("[REDACTED]") => {}
            _ => return Err(invalid()),
        }
        Ok(action)
    }
}

impl Tool for EditingTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn effects(&self, call: &ToolCall) -> Result<Vec<Effect>, RunError> {
        Ok(vec![match self.parse(call)? {
            Change::Edit { path, .. } | Change::Write { path, .. } => Effect::Write(path.into()),
            Change::Check { .. } => Effect::Unknown,
        }])
    }

    fn run<'a>(&'a self, call: &'a ToolCall) -> BoxFut<'a, Result<ToolOutput, RunError>> {
        Box::pin(async move {
            let action = self.parse(call)?;
            let service = self.service.clone();
            let call = call.clone();
            let failed = || error("tool_worker_failed");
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

pub fn editing(service: Arc<dyn Editor>) -> Result<Vec<Arc<dyn Tool>>, RunError> {
    let tool =
        |name: &str, description: &str, fields: &[&str]| -> Result<Arc<dyn Tool>, RunError> {
            let mut properties = json!({});
            for field in fields {
                properties[*field] = json!({"type":"string"});
            }
            let parameters = to_raw_value(&json!({
                "type": "object",
                "properties": properties,
                "required": fields,
                "additionalProperties": false,
            }))
            .map_err(|_| invalid())?;
            Ok(Arc::new(EditingTool {
                spec: ToolSpec {
                    name: name.into(),
                    description: description.into(),
                    parameters,
                    retry: RetrySafety::CheckFirst,
                },
                service: service.clone(),
            }))
        };
    Ok(vec![
        tool(
            "edit",
            "Read the file first. Replace one exact, unique old_string in a project-relative UTF-8 file with new_string. Omit line numbers and preserve line endings.",
            &["path", "old_string", "new_string"],
        )?,
        tool(
            "write",
            "Create or replace a complete project-relative UTF-8 file. Read an existing file first. The parent directory must exist.",
            &["path", "content"],
        )?,
        tool(
            "run_check",
            "Run a project check such as its tests in the sandbox and report the result. Plan mode discards changes.",
            &["command"],
        )?,
    ])
}
