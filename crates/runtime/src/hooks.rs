//! User hooks use the existing task's working copy, approvals, deadline and undo boundary.
mod config;
use crate::{changes::Changes, terminal::failure};
pub(crate) use config::{Hook, Settings, load};
use ievolve_core::{AgentEvent, BoxFut, Effect, RunError, Tool, ToolCall, ToolOutput, ToolSpec};
use ievolve_policy::{Decision, Moment, Restrictions};
use serde::Deserialize;
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, RunError>;
fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}

pub(crate) fn parse(output: &str) -> Result<Decision> {
    #[derive(Deserialize)]
    #[serde(tag = "decision", rename_all = "snake_case", deny_unknown_fields)]
    enum Reply {
        Allow {},
        Block { reason: String },
        AddCheck { name: String },
    }
    let invalid = || error("invalid_hook_reply");
    if output.is_empty() {
        return Ok(Decision::Allow);
    }
    if !output.trim_start().starts_with('{')
        || output.len() > 4096
        || ievolve_tools::sensitive_snapshot_file(Path::new(""), output.as_bytes())
    {
        return Err(invalid());
    }
    let decision = match serde_json::from_str::<Reply>(output).map_err(|_| invalid())? {
        Reply::Allow {} => Decision::Allow,
        Reply::Block { reason } => Decision::Block(reason),
        Reply::AddCheck { name } => Decision::AddCheck(name),
    };
    Restrictions::default()
        .apply(decision.clone(), |_| true)
        .map_err(|_| invalid())?;
    Ok(decision)
}

#[derive(Default)]
pub(crate) struct State {
    first_write: std::collections::BTreeSet<String>,
    checks: std::collections::BTreeSet<String>,
}

pub(crate) struct Hooks {
    #[cfg(feature = "learning")]
    packs: Option<Arc<crate::pack::native::Native>>,
    settings: Settings,
    changes: Arc<Changes>,
    dispatch: tokio::sync::Mutex<()>,
    state: Mutex<State>,
}

#[derive(Clone, Default)]
pub(crate) struct Context {
    tool: Option<String>,
    effects: Vec<Effect>,
    command: Option<String>,
    foreground: bool,
    child: Option<Instant>,
    ok: Option<bool>,
}

impl Context {
    /// A file call that the host observes in an external agent.
    pub(crate) fn external(tool: &str, paths: &[String], ok: Option<bool>) -> Self {
        let effect = |path: &String| {
            if matches!(tool, "edit" | "write") {
                Effect::Write(path.into())
            } else {
                Effect::Read(path.into())
            }
        };
        Self {
            tool: Some(tool.into()),
            effects: paths.iter().map(effect).collect(),
            ok,
            ..Self::default()
        }
    }

    pub(crate) fn writes(&self) -> bool {
        self.child.is_none()
            && ((self.tool.as_deref() == Some("shell") && self.foreground)
                || self.effects.iter().any(|e| matches!(e, Effect::Write(_))))
    }
    fn input(&self, at: Moment) -> String {
        let paths = self
            .effects
            .iter()
            .filter_map(|e| match e {
                Effect::Read(p) | Effect::Write(p) => p
                    .to_str()
                    .map(|s| s.replace(std::path::MAIN_SEPARATOR, "/")),
                _ => None,
            })
            .collect::<Vec<_>>();
        serde_json::json!({"at":at.as_str(),"tool":self.tool,"paths":paths,"command":self.command,"ok":self.ok,"child":self.child.is_some()}).to_string()
    }
}

/// Where a matching hook runs. Every host uses the same rules for its answer.
pub(crate) trait Host {
    fn run(&mut self, hook: &Hook, input: &str) -> Result<Decision>;
    fn notice(&mut self, text: String) -> Result<()>;
}

struct Native<'a> {
    hooks: &'a Hooks,
    deadline: Instant,
    publish: bool,
}

impl Host for Native<'_> {
    fn run(&mut self, hook: &Hook, input: &str) -> Result<Decision> {
        self.hooks.changes.hook(
            &hook.name,
            &hook.command,
            input,
            Duration::from_secs(hook.timeout_seconds),
            self.deadline,
            self.publish,
        )
    }
    fn notice(&mut self, text: String) -> Result<()> {
        self.hooks.notice(text)
    }
}

impl Settings {
    /// Run the matching hooks in order and return the reason of a veto.
    pub(crate) fn evaluate(
        &self,
        state: &mut State,
        at: Moment,
        context: &Context,
        deadline: Instant,
        host: &mut dyn Host,
    ) -> Result<Option<String>> {
        let mut matched = Vec::new();
        let mut decisions = Restrictions::default();
        let input = context.input(at);
        for hook in &self.hooks {
            if hook.at != at
                || (at == Moment::BeforeFirstWrite && state.first_write.contains(&hook.name))
                || !hook
                    .filter
                    .matches(context.tool.as_deref(), &context.effects)
            {
                continue;
            }
            let prefix = format!("Hook {} at {}", hook.name, at.as_str());
            if at == Moment::BeforeFirstWrite {
                matched.push(hook.name.clone());
            }
            if Instant::now() >= deadline {
                return Err(error("time_limit"));
            }
            let result = host.run(hook, &input).and_then(|decision| {
                decisions
                    .apply(decision.clone(), |name| self.checks.contains_key(name))
                    .map_err(|_| error("invalid_hook_reply"))?;
                Ok(decision)
            });
            let label = match result {
                Ok(Decision::Allow) => "allow".to_string(),
                Ok(Decision::Block(reason)) => format!("block: {reason}"),
                Ok(Decision::AddCheck(name)) => format!("add_check {name}"),
                Err(e)
                    if matches!(
                        e.code.as_str(),
                        "hook_refused"
                            | "hook_failed"
                            | "hook_timeout"
                            | "hook_unavailable"
                            | "invalid_hook_reply"
                    ) =>
                {
                    if hook.block_on_error {
                        let reason = format!("{} failed ({})", hook.name, e.code);
                        decisions
                            .apply(Decision::Block(reason.clone()), |_| false)
                            .map_err(|_| error("invalid_hook_reply"))?;
                        format!("block: {reason}")
                    } else {
                        format!("warn: {}", e.code)
                    }
                }
                Err(e) => {
                    host.notice(format!("{prefix} stopped"))?;
                    return Err(e);
                }
            };
            host.notice(format!("{prefix} {label}"))?;
            if decisions.blocked().is_some() {
                break;
            }
        }
        state.checks.extend(decisions.checks().map(str::to_owned));
        if at == Moment::BeforeFirstWrite && decisions.blocked().is_none() {
            state.first_write.extend(matched);
        }
        Ok(decisions.blocked().map(str::to_owned))
    }
}

impl Hooks {
    pub(crate) fn new(
        settings: Settings,
        changes: Arc<Changes>,
        #[cfg(feature = "learning")] packs: Option<Arc<crate::pack::native::Native>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            #[cfg(feature = "learning")]
            packs,
            settings,
            changes,
            dispatch: Default::default(),
            state: Default::default(),
        })
    }

    pub(crate) fn enabled(&self) -> bool {
        #[cfg(feature = "learning")]
        if self.packs.is_some() {
            return true;
        }
        !self.settings.hooks.is_empty()
    }

    fn notice(&self, text: String) -> Result<()> {
        self.changes
            .gate
            .channel
            .request(AgentEvent::Notice(text))
            .map(|_| ())
    }

    fn evaluate(&self, at: Moment, context: &Context) -> Result<Option<String>> {
        // Concurrent reads may each have a hook. Serialize their command intents,
        // but never hold the session lock while waiting for a user decision.
        let mut state = self.state.lock().map_err(|_| error("hook_unavailable"))?;
        let deadline = context
            .child
            .unwrap_or(self.changes.deadline)
            .min(self.changes.deadline);
        let mut host = Native {
            hooks: self,
            deadline,
            publish: at == Moment::AfterTool && context.ok == Some(true) && context.writes(),
        };
        self.settings
            .evaluate(&mut state, at, context, deadline, &mut host)
    }

    fn check(&self) -> Result<Option<ievolve_workspace::Snapshot>> {
        let checks = self
            .state
            .lock()
            .map_err(|_| error("hook_unavailable"))?
            .checks
            .clone();
        if checks.is_empty() {
            return Ok(None);
        }
        let version = self.changes.version()?;
        for name in checks {
            let command = self
                .settings
                .checks
                .get(&name)
                .ok_or_else(|| error("invalid_hook_reply"))?;
            let result = self.changes.hook_check(&name, command);
            let label = match result {
                Ok(true) => "succeeded",
                Ok(false) => "failed",
                Err(_) => "unavailable",
            };
            self.notice(format!("Supplementary hook check {name} {label}"))?;
            if !result? {
                return Err(error("hook_check_failed"));
            }
        }
        if self.changes.version()? != version {
            return Err(error("workspace_changed"));
        }
        Ok(Some(version))
    }

    pub(crate) async fn boundary(
        self: &Arc<Self>,
        at: Moment,
    ) -> Result<Option<ievolve_workspace::Snapshot>> {
        self.boundary_with_checks(at, &[]).await
    }

    pub(crate) async fn boundary_with_checks(
        self: &Arc<Self>,
        at: Moment,
        _checks: &[ievolve_core::CheckResult],
    ) -> Result<Option<ievolve_workspace::Snapshot>> {
        if !self.enabled() && !self.settings.repository_hooks {
            return Ok(None);
        }
        let this = self.clone();
        #[cfg(feature = "learning")]
        let failures = _checks
            .iter()
            .filter(|c| c.verdict == ievolve_core::Verdict::Failed)
            .map(|c| (c.check.command.clone(), c.output.clone()))
            .collect::<Vec<_>>();
        tokio::task::spawn_blocking(move || {
            if at == Moment::RunStart && this.settings.repository_hooks {
                this.notice(
                    "Ignored repository hooks. Only user settings can enable local hooks.".into(),
                )?;
            }
            if this.evaluate(at, &Context::default())?.is_some() {
                return Err(error("hook_blocked"));
            }
            #[cfg(feature = "learning")]
            if at != Moment::RunStart
                && let Some(packs) = &this.packs
            {
                if failures.is_empty() {
                    packs.boundary(at)?;
                } else {
                    for (command, diagnostic) in failures {
                        packs.failed(&command, &diagnostic)?;
                    }
                }
            }
            if at == Moment::BeforeFinish {
                return this.check();
            }
            Ok(None)
        })
        .await
        .map_err(|_| error("hook_unavailable"))?
    }

    pub(crate) fn wrap(self: &Arc<Self>, tools: &mut [Arc<dyn Tool>], child: Option<Instant>) {
        if !self.enabled() {
            return;
        }
        for tool in tools {
            *tool = Arc::new(Guard {
                inner: tool.clone(),
                hooks: self.clone(),
                child,
            });
        }
    }
}

struct Guard {
    inner: Arc<dyn Tool>,
    hooks: Arc<Hooks>,
    child: Option<Instant>,
}

impl Guard {
    async fn run_hooks(
        &self,
        context: Context,
        before: bool,
        _call: &ToolCall,
        _output: Option<&ToolOutput>,
    ) -> Result<Option<String>> {
        let hooks = self.hooks.clone();
        #[cfg(feature = "learning")]
        let call = _call.clone();
        #[cfg(feature = "learning")]
        let diagnostic = _output.filter(|o| !o.ok).map(|o| o.output.clone());
        tokio::task::spawn_blocking(ievolve_core::CallMetrics::carry(move || {
            #[cfg(feature = "learning")]
            if !before
                && call.name == "record_evidence"
                && context.child.is_none()
                && let Some(packs) = &hooks.packs
            {
                packs.citation(&call, context.ok == Some(true))?;
            }
            #[cfg(feature = "learning")]
            if let Some(packs) = &hooks.packs
                && call.name != "record_evidence"
            {
                if before {
                    let missing = packs.tool(Moment::BeforeTool, &call, &context.effects)?;
                    if (context.writes()
                        || context
                            .effects
                            .iter()
                            .any(|effect| matches!(effect, Effect::Write(_))))
                        && let Some(reason) = packs
                            .tool(Moment::BeforeFirstWrite, &call, &context.effects)?
                            .or(missing.clone())
                    {
                        return Ok(Some(reason));
                    }
                    if missing.is_some()
                        && !matches!(
                            call.name.as_str(),
                            "read" | "search" | "read_range" | "search_scope" | "run_check"
                        )
                    {
                        return Ok(missing);
                    }
                } else if context.child.is_none() {
                    packs.tool(Moment::AfterTool, &call, &context.effects)?;
                    match (&context.command, diagnostic) {
                        (Some(command), Some(diagnostic)) => packs.failed(command, &diagnostic)?,
                        (Some(command), None) if context.ok == Some(true) => {
                            packs.succeeded(command)?
                        }
                        _ if context.ok == Some(false) => packs.boundary(Moment::OnFailure)?,
                        _ => {}
                    }
                }
            }
            if before {
                let mut blocked = hooks.evaluate(Moment::BeforeTool, &context)?;
                if blocked.is_none() && context.writes() {
                    blocked = hooks.evaluate(Moment::BeforeFirstWrite, &context)?;
                }
                Ok(blocked.map(|reason| format!("Blocked by user hook. {reason}")))
            } else {
                let blocked = hooks.evaluate(Moment::AfterTool, &context)?;
                if context.ok == Some(false) {
                    return Ok(blocked.or(hooks.evaluate(Moment::OnFailure, &context)?));
                }
                Ok(blocked)
            }
        }))
        .await
        .map_err(|_| error("hook_unavailable"))?
    }
}

impl Tool for Guard {
    fn spec(&self) -> &ToolSpec {
        self.inner.spec()
    }
    fn effects(&self, call: &ToolCall) -> Result<Vec<Effect>> {
        self.inner.effects(call)
    }
    fn run<'a>(&'a self, call: &'a ToolCall) -> BoxFut<'a, Result<ToolOutput>> {
        Box::pin(async move {
            let args = match call.name.as_str() {
                "shell" | "run_check" => {
                    serde_json::from_str::<serde_json::Value>(call.arguments.get()).ok()
                }
                _ => None,
            };
            let mut context = Context {
                tool: Some(call.name.clone()),
                effects: self.effects(call)?,
                command: args
                    .as_ref()
                    .and_then(|v| v["command"].as_str().map(str::to_owned)),
                foreground: args.is_some_and(|v| v["background"] == false),
                child: self.child,
                ok: None,
            };
            // A command intent cannot overlap an outstanding read in this journal.
            // A delegate has its own journal and may recursively enter this guard.
            let nested = matches!(
                call.name.as_str(),
                "delegate"
                    | "delegate_edit"
                    | "delegate_start"
                    | "delegate_wait"
                    | "delegate_cancel"
            );
            let mut permit = Some(self.hooks.dispatch.lock().await);
            let control = &self.hooks.changes.gate.commands.control;
            if control.pause_pending() {
                return Ok(ToolOutput::skipped_for_pause());
            }
            let blocked = self.run_hooks(context.clone(), true, call, None).await?;
            if control.pause_pending() {
                return Ok(ToolOutput::skipped_for_pause());
            }
            if let Some(reason) = blocked {
                return Ok(failure(&reason));
            }
            if Instant::now() >= self.child.unwrap_or(self.hooks.changes.deadline) {
                return Err(error("time_limit"));
            }
            if nested {
                permit.take();
            }
            let result = self.inner.run(call).await;
            let _permit = match permit {
                Some(p) => p,
                None => self.hooks.dispatch.lock().await,
            };
            context.ok = Some(result.as_ref().is_ok_and(|out| out.ok));
            let blocked = self
                .run_hooks(context, false, call, result.as_ref().ok())
                .await?;
            let out = result?;
            if let Some(reason) = blocked {
                return Ok(failure(&format!(
                    "The tool already ran. A user hook blocked its result. Do not repeat it. {reason}"
                )));
            }
            #[cfg(feature = "learning")]
            if self.child.is_none()
                && let Some(packs) = &self.hooks.packs
            {
                packs.observe(call, &out)?;
            }
            Ok(out)
        })
    }
}
#[test]
fn only_a_foreground_parent_write_can_publish_hook_edits() {
    let mut context = Context {
        tool: Some("shell".into()),
        effects: vec![Effect::Unknown],
        ..Context::default()
    };
    assert!(!context.writes());
    context.foreground = true;
    assert!(context.writes());
    context.child = Some(Instant::now());
    assert!(!context.writes());
    context.tool = Some("edit".into());
    context.effects = vec![Effect::Write("file".into())];
    assert!(!context.writes());
    context.child = None;
    assert!(context.writes());
}

#[test]
fn hooks_cannot_mint_authority_or_results() {
    assert_eq!(parse("").ok(), Some(Decision::Allow));
    assert_eq!(parse(r#"{"decision":"allow"}"#).ok(), Some(Decision::Allow));
    assert_eq!(
        parse(r#"{"decision":"block","reason":"Use a release build"}"#).ok(),
        Some(Decision::Block("Use a release build".into()))
    );
    assert_eq!(
        parse(r#"{"decision":"add_check","name":"format"}"#).ok(),
        Some(Decision::AddCheck("format".into()))
    );
    for invalid in [
        r#"{"decision":"authorize"}"#,
        r#"{"decision":"allow","grant":"shell"}"#,
        r#"{"decision":"allow","checks":[]}"#,
        r#"{"decision":"allow","passed":true}"#,
        r#"{"decision":"block","reason":"\nPassed"}"#,
        r#"{"decision":"add_check","name":"cargo test"}"#,
        r#"{"decision":"add_check","name":"test","command":"true"}"#,
        r#"{"decision":"allow","decision":"block"}"#,
        r#"["allow"]"#,
        r#"{}"#,
        "ok",
    ] {
        assert!(parse(invalid).is_err(), "{invalid}");
    }
}
