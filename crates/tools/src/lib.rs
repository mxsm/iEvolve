//! Project tools. The same validated arguments drive authorization and execution.
mod discussion;
mod editing;
mod files;
mod instructions;
mod scan;
mod skills;
mod staging;
pub use skills::SkillFile;
mod terminal;

pub use discussion::{Discussion, discussion};
pub use editing::{Change, Editor, editing};
pub use instructions::instructions;
pub use staging::{Project, sensitive_snapshot_file};
pub use terminal::{Terminal, TerminalAction, terminal, writable_terminal};

use files::Directory;
use ievolve_core::{BoxFut, Effect, RetrySafety, RunError, Tool, ToolCall, ToolOutput, ToolSpec};
use serde::Deserialize;
use serde_json::{json, value::to_raw_value};
use std::{path::Path, sync::Arc};

const MAX_OUTPUT: usize = 4096;

pub type Observer = Arc<dyn Fn(&str, &[u8]) + Send + Sync>;

struct ProjectTool {
    spec: ToolSpec,
    root: Arc<Directory>,
    observe: Option<Observer>,
}

enum Request {
    Read(String),
    Search(String),
}

fn invalid() -> RunError {
    RunError {
        code: "invalid_arguments".into(),
    }
}

impl ProjectTool {
    fn parse(&self, call: &ToolCall) -> Result<Request, RunError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Read {
            path: String,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Search {
            query: String,
        }

        let raw = call.arguments.get();
        if call.name != self.spec.name || raw.len() > 8192 || !raw.trim_start().starts_with('{') {
            return Err(invalid());
        }
        match call.name.as_str() {
            "read" => {
                let Read { path } = serde_json::from_str(raw).map_err(|_| invalid())?;
                Ok(Request::Read(scan::relative(path)?))
            }
            "search" => {
                let Search { query } = serde_json::from_str(raw).map_err(|_| invalid())?;
                if query.is_empty() || query.len() > 512 || query.contains(['\n', '\r', '\0']) {
                    return Err(invalid());
                }
                Ok(Request::Search(query))
            }
            _ => Err(invalid()),
        }
    }
}

impl Tool for ProjectTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn effects(&self, call: &ToolCall) -> Result<Vec<Effect>, RunError> {
        let path = match self.parse(call)? {
            Request::Read(path) => path.into(),
            Request::Search(_) => ".".into(),
        };
        Ok(vec![Effect::Read(path)])
    }

    fn run<'a>(&'a self, call: &'a ToolCall) -> BoxFut<'a, Result<ToolOutput, RunError>> {
        Box::pin(async move {
            let request = self.parse(call)?;
            let root = Arc::clone(&self.root);
            let observe = self.observe.clone();
            let scan = move || scan::run(&root, &request, observe.as_ref());
            let result = if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn_blocking(scan).await.map_err(|_| RunError {
                    code: "tool_worker_failed".into(),
                })?
            } else {
                scan()
            };
            Ok(match result {
                Ok(output) => ToolOutput { ok: true, output },
                Err(_) => ToolOutput {
                    ok: false,
                    output: "Project text unavailable or access denied.".into(),
                },
            })
        })
    }
}

pub fn read_only(project: &Path) -> Result<Vec<Arc<dyn Tool>>, RunError> {
    readers(project, None)
}

/// Observe complete bytes from the same read as the numbered, bounded output.
/// Searches and failed requests do not establish a version for editing.
pub fn read_tracked(project: &Path, observe: Observer) -> Result<Vec<Arc<dyn Tool>>, RunError> {
    readers(project, Some(observe))
}

fn readers(project: &Path, observe: Option<Observer>) -> Result<Vec<Arc<dyn Tool>>, RunError> {
    let root = Arc::new(Directory::project(project).map_err(|_| RunError {
        code: "invalid_project".into(),
    })?);
    let tool = |name: &str, key: &str, description: &str| -> Result<Arc<dyn Tool>, RunError> {
        let parameters = to_raw_value(&json!({
            "type": "object",
            "properties": {(key): {"type": "string"}},
            "required": [key],
            "additionalProperties": false,
        }))
        .map_err(|_| invalid())?;
        Ok(Arc::new(ProjectTool {
            root: Arc::clone(&root),
            observe: observe.clone(),
            spec: ToolSpec {
                name: name.into(),
                description: description.into(),
                parameters,
                retry: RetrySafety::Repeatable,
            },
        }))
    };
    Ok(vec![
        tool(
            "read",
            "path",
            "Read numbered lines of a UTF-8 project file by relative path, e.g. src/main.rs. Output is bounded.",
        )?,
        tool(
            "search",
            "query",
            "Find a case-sensitive literal in project text. Returns bounded path:line: text matches.",
        )?,
    ])
}

#[cfg(test)]
mod tests;
