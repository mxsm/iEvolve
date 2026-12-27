//! Pack requirements and their sources live only for the current task.
use super::inputs::{allowed, safe};
use crate::{changes::slashes, terminal::failure};
use ievolve_core::{BoxFut, Effect, RetrySafety, RunError, Tool, ToolCall, ToolOutput, ToolSpec};
use ievolve_policy::valid_name;
use ievolve_tools::Project;
use serde::Deserialize;
use serde_json::{json, value::to_raw_value};
use std::{
    collections::{BTreeMap, VecDeque},
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
};

const NAME: &str = "record_evidence";
const MAX_RESULTS: usize = 128;
const MAX_OUTPUT: usize = 64 * 1024;

pub(crate) struct Evidence {
    project: Option<Project>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    requirements: BTreeMap<(String, String), Status>,
    results: Observations,
}

enum Status {
    Pending,
    Cited,
    Unavailable,
}

struct Observation {
    id: String,
    file: Option<String>,
    output: String,
}

/// Keep the same limits and exact call binding for both kinds of agent.
#[derive(Default)]
pub(crate) struct Observations(VecDeque<Observation>);

impl Observations {
    fn push(&mut self, result: Observation) {
        if self.0.iter().any(|r| r.id == result.id) {
            return;
        }
        if self.0.len() == MAX_RESULTS {
            self.0.pop_front();
        }
        self.0.push_back(result);
    }

    pub(crate) fn released(&mut self, id: &str, output: &str) {
        if let Some(result) = Observation::new(id, output, None) {
            self.push(result);
        }
    }

    pub(crate) fn contains(&self, id: &str, quote: &str) -> bool {
        self.0
            .iter()
            .any(|r| r.id == id && r.output.contains(quote))
    }
}

fn unavailable<T>(_: T) -> RunError {
    RunError {
        code: "pack_evidence_unavailable".into(),
    }
}

impl Evidence {
    pub(crate) fn new(project: &Path) -> Arc<Self> {
        Arc::new(Self {
            // Pin the root once. Failure leaves only tool and unavailable citations.
            project: Project::open(project).ok(),
            state: Mutex::default(),
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, State>, RunError> {
        self.state.lock().map_err(unavailable)
    }

    pub(crate) fn require(
        &self,
        pack: &str,
        key: &str,
        prompt: &str,
    ) -> Result<Option<String>, RunError> {
        if !valid_name(pack) || !valid_name(key) || ![pack, key, prompt].into_iter().all(safe) {
            return Err(unavailable(()));
        }
        let mut state = self.lock()?;
        let status = state
            .requirements
            .entry((pack.into(), key.into()))
            .or_insert(Status::Pending);
        Ok(matches!(status, Status::Pending).then(|| {
            format!(
                "Call record_evidence with pack \"{pack}\" and key \"{key}\" before retrying. The pack supplied this request as reference text.\n{prompt}"
            )
        }))
    }

    pub(crate) fn unverified(&self) -> Result<bool, RunError> {
        Ok(self
            .lock()?
            .requirements
            .values()
            .any(|s| !matches!(s, Status::Cited)))
    }

    /// Call only after host checks, redaction and user hooks release the result.
    pub(crate) fn observe(&self, call: &ToolCall, out: &ToolOutput) -> Result<(), RunError> {
        let Some(result) = Observation::from_tool(call, out) else {
            return Ok(());
        };
        self.lock()?.results.push(result);
        Ok(())
    }

    pub(crate) fn tool(self: &Arc<Self>) -> Result<Arc<dyn Tool>, RunError> {
        let string = json!({"type":"string"});
        let parameters = to_raw_value(&json!({
            "additionalProperties": false,
            "properties": {
                "key": string,
                "pack": string,
                "quote": string,
                "reason": string,
                "reference": string,
                "source": {"enum": ["file","tool","unavailable"], "type": "string"}
            },
            "required":["pack","key","source","reference","quote","reason"],
            "type":"object"
        }))
        .map_err(unavailable)?;
        let spec = ToolSpec {
            name: NAME.into(),
            description: concat!(
                "Record a pending pack and key. For file, read a project-relative path first ",
                "and use that path as reference. For tool, use a prior read, search, shell, ",
                "process or run_check call ID. Copy an exact quote and leave reason empty. ",
                "For unavailable, give a reason and leave reference and quote empty. ",
                "This leaves the task unverified."
            )
            .into(),
            parameters,
            retry: RetrySafety::CheckFirst,
        };
        Ok(Arc::new(Record {
            spec,
            task: self.clone(),
        }))
    }

    fn record(&self, request: Request) -> Result<ToolOutput, RunError> {
        let mut state = self.lock()?;
        let State {
            requirements,
            results,
        } = &mut *state;
        let Some(status @ Status::Pending) = requirements.get_mut(&(request.pack, request.key))
        else {
            return Ok(failure(
                "No pending evidence request matches that pack and key.",
            ));
        };
        let reference = &request.reference;
        let quote = &request.quote;
        let outcome = match request.source {
            Source::Unavailable => Status::Unavailable,
            Source::Tool if results.contains(reference, quote) => Status::Cited,
            Source::File
                if results.0.iter().any(|r| r.shows(reference, quote))
                    && self.current(reference, quote) =>
            {
                Status::Cited
            }
            _ => {
                return Ok(failure(
                    "Quote not confirmed. Cite a visible result or explain why evidence is unavailable.",
                ));
            }
        };
        let message = match outcome {
            Status::Unavailable => "Evidence unavailable. The task remains unverified.",
            _ => "Quote confirmed. Acceptance checks are unchanged.",
        };
        *status = outcome;
        Ok(ToolOutput {
            ok: true,
            image: None,
            output: message.into(),
        })
    }

    // A visible quote is necessary even for a permitted file. Never probe a
    // guessed path or unseen text beyond the reader's output limit.
    fn current(&self, path: &str, quote: &str) -> bool {
        self.project
            .as_ref()
            .and_then(|project| project.current(path).ok().flatten())
            .is_some_and(|bytes| {
                std::str::from_utf8(&bytes).is_ok_and(|text| safe(text) && text.contains(quote))
            })
    }
}

impl Observation {
    fn new(id: &str, output: &str, file: Option<String>) -> Option<Self> {
        (output.len() <= MAX_OUTPUT && identifier(id) && safe(output)).then(|| Self {
            id: id.to_owned(),
            file,
            output: output.to_owned(),
        })
    }

    fn from_tool(call: &ToolCall, out: &ToolOutput) -> Option<Self> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Read {
            path: String,
        }

        if out.image.is_some() || out.output.len() > MAX_OUTPUT {
            return None;
        }
        let file = match call.name.as_str() {
            "read" if out.ok => {
                let read: Read = serde_json::from_str(call.arguments.get()).ok()?;
                let path = slashes(&read.path);
                if !allowed(&path) {
                    return None;
                }
                Some(path)
            }
            "search"
                if out.ok
                    && out.output.lines().all(|line| {
                        line.split_once(':').is_some_and(|(path, _)| allowed(path))
                    }) =>
            {
                None
            }
            // A nonzero exit is useful evidence of a regression. A refusal
            // from the host has no command receipt and cannot be cited.
            "run_check" | "shell" | "process" if out.ok || failed_command(&out.output) => None,
            _ => return None,
        };
        Self::new(&call.call_id, &out.output, file)
    }

    fn shows(&self, path: &str, quote: &str) -> bool {
        if self.file.as_deref() != Some(path) {
            return false;
        }
        // The text reader numbers lines and displays CRLF as LF. Compare the
        // requested bytes verbatim against the file independently.
        let visible: String = self
            .output
            .split_inclusive('\n')
            .filter_map(|line| line.split_once(": ").map(|(_, text)| text))
            .collect();
        visible.contains(&quote.replace("\r\n", "\n"))
    }
}

fn failed_command(output: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(output).is_ok_and(|result| {
        result["exit"].as_i64().is_some_and(|exit| exit != 0) && result["output"].is_string()
    })
}

fn identifier(value: &str) -> bool {
    !value.trim().is_empty()
        && value.len() <= 256
        && !value.chars().any(char::is_control)
        && safe(value)
}

// The provider schema accepts a string only. Do not accept externally
// tagged objects, which serde would otherwise allow for a unit variant.
#[derive(Deserialize)]
#[serde(try_from = "String")]
pub(crate) enum Source {
    File,
    Tool,
    Unavailable,
}

impl TryFrom<String> for Source {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        match value.as_str() {
            "file" => Ok(Self::File),
            "tool" => Ok(Self::Tool),
            "unavailable" => Ok(Self::Unavailable),
            _ => Err("invalid evidence source"),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub(crate) pack: String,
    pub(crate) key: String,
    pub(crate) source: Source,
    pub(crate) reference: String,
    pub(crate) quote: String,
    reason: String,
}

impl Request {
    fn parse(call: &ToolCall) -> Result<Self, RunError> {
        let request = Self::arguments(call.arguments.get())?;
        if call.name != NAME
            || !identifier(&call.call_id)
            || matches!(request.source, Source::Tool) && request.reference == call.call_id
        {
            return Err(RunError {
                code: "invalid_arguments".into(),
            });
        }
        Ok(request)
    }

    pub(crate) fn arguments(raw: &str) -> Result<Self, RunError> {
        let invalid = || RunError {
            code: "invalid_arguments".into(),
        };
        if raw.len() > 16384 || !raw.trim_start().starts_with('{') {
            return Err(invalid());
        }
        let request: Self = serde_json::from_str(raw).map_err(|_| invalid())?;
        let Self {
            pack,
            key,
            source,
            reference,
            quote,
            reason,
        } = &request;
        let cited =
            reason.is_empty() && !quote.trim().is_empty() && quote.len() <= 4096 && safe(quote);
        let valid = match source {
            Source::File => cited && allowed(reference),
            Source::Tool => cited && identifier(reference),
            Source::Unavailable => {
                reference.is_empty()
                    && quote.is_empty()
                    && !reason.trim().is_empty()
                    && reason.len() <= 4096
                    && !reason.chars().any(char::is_control)
                    && safe(reason)
            }
        };
        if !valid || !valid_name(pack) || !valid_name(key) || !safe(pack) || !safe(key) {
            return Err(invalid());
        }
        Ok(request)
    }
}

pub(super) fn citation(call: &ToolCall) -> Option<(String, &'static str)> {
    let request = Request::parse(call).ok()?;
    let source = match request.source {
        Source::File => "file",
        Source::Tool => "tool",
        Source::Unavailable => "unavailable",
    };
    Some((request.pack, source))
}

struct Record {
    spec: ToolSpec,
    task: Arc<Evidence>,
}

impl Tool for Record {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn effects(&self, call: &ToolCall) -> Result<Vec<Effect>, RunError> {
        let request = Request::parse(call)?;
        Ok(match request.source {
            Source::File => vec![Effect::Read(request.reference.into())],
            _ => vec![],
        })
    }

    fn run<'a>(&'a self, call: &'a ToolCall) -> BoxFut<'a, Result<ToolOutput, RunError>> {
        Box::pin(async move {
            let request = Request::parse(call)?;
            let task = self.task.clone();
            tokio::task::spawn_blocking(move || task.record(request))
                .await
                .map_err(unavailable)?
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Evidence;
    use ievolve_core::{Effect, RetrySafety, Tool, ToolCall, ToolOutput};
    use serde_json::{Value, json, value::to_raw_value};
    use std::fs;

    type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn call(id: &str, name: &str, args: Value) -> Test<ToolCall> {
        Ok(ToolCall {
            call_id: id.into(),
            name: name.into(),
            arguments: to_raw_value(&args)?,
        })
    }

    fn citation(source: &str, reference: &str, quote: &str) -> Value {
        json!({"pack":"compat", "key":"clients", "source":source,
               "reference":reference, "quote":quote, "reason":""})
    }

    async fn submit(tool: &dyn Tool, args: Value) -> Test<ToolOutput> {
        Ok(tool.run(&call("submit", "record_evidence", args)?).await?)
    }

    #[tokio::test]
    async fn only_the_controller_can_open_a_requirement_and_unavailable_keeps_it_unverified() -> Test
    {
        let project = tempfile::tempdir()?;
        let task = Evidence::new(project.path());
        let tool = task.tool()?;
        let mut args = citation("unavailable", "", "");
        args["reason"] = json!("No release history exists.");
        assert!(!submit(&*tool, args.clone()).await?.ok);
        assert!(!task.unverified()?);

        let ask = || task.require("compat", "clients", "Find supported clients.");
        let block = ask()?.ok_or("missing block")?;
        for name in [
            "compat",
            "clients",
            "Find supported clients.",
            "record_evidence",
        ] {
            assert!(block.contains(name));
        }
        for field in ["pack", "key"] {
            let mut wrong = args.clone();
            wrong[field] = json!("another");
            assert!(!submit(&*tool, wrong).await?.ok);
        }
        assert!(task.unverified()?);
        assert_eq!(ask()?, Some(block));
        let result = submit(&*tool, args.clone()).await?;
        assert!(result.ok && result.output.contains("unverified"));
        assert!(!result.output.contains("release history"));
        assert!(ask()?.is_none());
        assert!(!submit(&*tool, args).await?.ok);
        assert!(
            task.require("other", "clients", "Another request")?
                .is_some()
        );
        assert!(task.unverified()?);
        Ok(())
    }

    #[tokio::test]
    async fn file_quotes_need_a_visible_read_and_an_exact_match_in_the_current_permitted_file()
    -> Test {
        let project = tempfile::tempdir()?;
        let root = project.path();
        let path = "clients.txt";
        let file = root.join(path);
        let text = format!("legacy\r\n支持 v1\r\n{}\nnever shown", "x".repeat(5000));
        fs::write(&file, &text)?;
        let task = Evidence::new(root);
        let tool = task.tool()?;
        let claim = |quote| citation("file", path, quote);
        let args = claim("legacy\r\n支持 v1");
        assert!(
            task.require("compat", "clients", "Find versions")?
                .is_some()
        );
        assert!(!submit(&*tool, args.clone()).await?.ok);

        let read = call("read-1", "read", json!({"path":path}))?;
        let reader = ievolve_tools::read_only(root)?
            .into_iter()
            .find(|t| t.spec().name == "read")
            .ok_or("no reader")?;
        let output = reader.run(&read).await?;
        assert!(output.ok && !output.output.contains("never shown"));
        task.observe(&read, &output)?;
        for bad in ["2: 支持 v1", "legacy\n支持 v1", "支持 v2", "never shown"] {
            let denied = submit(&*tool, claim(bad)).await?;
            assert!(!denied.ok && !denied.output.contains(bad));
        }
        fs::write(root.join(".gitignore"), path)?;
        assert!(!submit(&*tool, args.clone()).await?.ok);
        fs::remove_file(root.join(".gitignore"))?;
        fs::hard_link(&file, root.join("alias"))?;
        assert!(!submit(&*tool, args.clone()).await?.ok);
        fs::remove_file(root.join("alias"))?;
        fs::write(&file, "changed")?;
        assert!(!submit(&*tool, args.clone()).await?.ok);
        assert!(task.unverified()?);

        fs::write(&file, text)?;
        let confirmed = submit(&*tool, args).await?;
        assert!(confirmed.ok && !confirmed.output.contains("legacy"));
        assert!(!task.unverified()?);
        Ok(())
    }

    #[tokio::test]
    async fn tool_quotes_bind_to_a_prior_result_in_this_task_and_project() -> Test {
        let project = tempfile::tempdir()?;
        let other = tempfile::tempdir()?;
        let task = Evidence::new(project.path());
        let tool = task.tool()?;
        let check = call("tested", "run_check", json!({"command":"test clients"}))?;
        let result = ToolOutput {
            image: None,
            ok: false,
            output: json!({"exit":1,"output":"v1 failed"}).to_string(),
        };
        task.observe(&check, &result)?;
        let args = citation("tool", "tested", "v1 failed");
        assert!(!submit(&*tool, args.clone()).await?.ok);
        for root in [project.path(), other.path()] {
            let isolated = Evidence::new(root);
            assert!(
                isolated
                    .require("compat", "clients", "Find versions")?
                    .is_some()
            );
            assert!(!submit(&*isolated.tool()?, args.clone()).await?.ok);
            assert!(isolated.unverified()?);
        }

        assert!(
            task.require("compat", "clients", "Find versions")?
                .is_some()
        );
        for (id, quote) in [
            ("unseen", "v1 failed"),
            ("tested", "v1 passed"),
            ("tested", "test clients"),
        ] {
            assert!(!submit(&*tool, citation("tool", id, quote)).await?.ok);
        }
        assert!(submit(&*tool, args).await?.ok);
        assert!(
            task.require("compat", "clients", "Find versions")?
                .is_none()
        );
        assert!(!task.unverified()?);
        Ok(())
    }

    #[tokio::test]
    async fn long_tasks_can_still_cite_new_results() -> Test {
        let project = tempfile::tempdir()?;
        let task = Evidence::new(project.path());
        let tool = task.tool()?;
        let result = ToolOutput {
            image: None,
            ok: true,
            output: "v1 supported".into(),
        };
        for i in 0..256 {
            task.observe(&call(&format!("result-{i}"), "shell", json!({}))?, &result)?;
        }
        assert!(
            task.require("compat", "clients", "Find versions")?
                .is_some()
        );
        assert!(
            submit(&*tool, citation("tool", "result-255", "v1 supported"))
                .await?
                .ok
        );
        assert!(!task.unverified()?);
        Ok(())
    }

    #[tokio::test]
    async fn never_accept_questions_blocked_reads_or_sensitive_output_as_tool_evidence() -> Test {
        let project = tempfile::tempdir()?;
        let task = Evidence::new(project.path());
        let tool = task.tool()?;
        assert!(
            task.require("compat", "clients", "Find versions")?
                .is_some()
        );
        for (id, name, args, ok, output) in [
            ("user", "ask_user", json!({}), true, "private reply"),
            (
                "policy",
                "record_evidence",
                json!({}),
                true,
                "private policy",
            ),
            (
                "denied",
                "read",
                json!({"path":"notes.md"}),
                false,
                "private refusal",
            ),
            (
                "secret",
                "read",
                json!({"path":".ssh/config"}),
                true,
                "1: private",
            ),
            (
                "search",
                "search",
                json!({"query":"test"}),
                true,
                "secrets/data:1: private",
            ),
            ("masked", "shell", json!({}), true, "private [REDACTED]"),
            (
                "key",
                "shell",
                json!({}),
                true,
                "private -----BEGIN PRIVATE KEY-----",
            ),
        ] {
            let observed = ToolOutput {
                image: None,
                ok,
                output: output.into(),
            };
            task.observe(&call(id, name, args)?, &observed)?;
            let result = submit(&*tool, citation("tool", id, "private")).await?;
            assert!(!result.ok && !result.output.contains("private"));
        }
        assert!(task.unverified()?);
        Ok(())
    }

    #[test]
    fn strict_arguments_declare_at_most_one_safe_read_and_never_grant_permissions() -> Test {
        let project = tempfile::tempdir()?;
        let task = Evidence::new(project.path());
        let tool = task.tool()?;
        let spec = tool.spec();
        assert_eq!(spec.name, "record_evidence");
        assert_eq!(spec.retry, RetrySafety::CheckFirst);
        let schema: Value = serde_json::from_str(spec.parameters.get())?;
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(
            schema["required"],
            json!(["pack", "key", "source", "reference", "quote", "reason"])
        );
        let effects = |args| -> Test<Vec<Effect>> {
            Ok(tool.effects(&call("submit", "record_evidence", args)?)?)
        };
        let file = citation("file", "src/clients.rs", "v1");
        assert_eq!(
            effects(file.clone())?,
            [Effect::Read("src/clients.rs".into())]
        );
        assert!(effects(citation("tool", "check", "v1"))?.is_empty());
        for path in [
            "../elsewhere",
            "/root",
            "C:/outside",
            "a//file",
            ".env",
            ".git/config",
            ".ssh/config",
            "secrets/a",
            "file.key",
            "NUL",
            "target/data",
            "file:stream",
        ] {
            assert!(effects(citation("file", path, "v1")).is_err());
        }
        for (field, value) in [
            ("command", json!("run")),
            ("grant", json!(true)),
            ("passed", json!(true)),
            ("source", json!("anything")),
            ("source", json!({"file":null})),
            ("key", Value::Null),
            ("quote", json!(" ")),
            ("quote", json!(format!("ghp_{}", "x".repeat(24)))),
            ("reason", json!("mixed")),
        ] {
            let mut wrong = file.clone();
            wrong[field] = value;
            assert!(effects(wrong).is_err());
        }
        let mut unavailable = citation("unavailable", "", "");
        unavailable["reason"] = json!("   ");
        assert!(effects(unavailable).is_err());
        assert!(!task.unverified()?);
        Ok(())
    }
}
