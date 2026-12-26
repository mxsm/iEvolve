use crate::{
    CloudAccess,
    capture::{Capture, RecordingProvider, RunLog},
    meter::Meter,
};
use ievolve_core::{AgentEvent, ModelError, ModelProvider, ModelRequest, NewInput, RunError};
use ievolve_model::openai::{DEFAULT_EFFORT, DEFAULT_MODEL, PriceTable};
use ievolve_supervisor::Session;
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

pub use ievolve_kernel::Limits;
pub const DEFAULT_LIMITS: Limits = Limits {
    turns: 16,
    usd_micros: 3_000_000,
};

pub struct SessionOptions<'a> {
    pub id: Option<&'a str>,
    pub limits: Limits,
    pub record: Option<&'a Path>,
    pub mode: crate::PermissionMode,
    pub plan: bool,
    pub approve_plan: bool,
    pub user: Option<&'a dyn crate::User>,
}

fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}

impl CloudAccess {
    /// Read an authenticated snapshot without taking ownership or contacting the provider.
    pub fn watch(&self, project: &Path, id: &str) -> Result<Vec<Vec<u8>>, RunError> {
        let root = self
            .consent
            .state_root(project, false)
            .map_err(|_| error("session_missing"))?;
        Session::observe(&root, &*self.credentials, id)
    }

    pub async fn run_session(
        &self,
        project: &Path,
        id: Option<&str>,
        goal: &str,
        limits: Limits,
        record: Option<&Path>,
        emit: impl FnMut(AgentEvent) -> Result<(), RunError> + Send,
    ) -> Result<(), RunError> {
        self.run(
            project,
            goal,
            SessionOptions {
                id,
                limits,
                record,
                mode: crate::PermissionMode::ReadOnly,
                plan: false,
                approve_plan: false,
                user: None,
            },
            emit,
        )
        .await
    }

    pub async fn run(
        &self,
        project: &Path,
        goal: &str,
        options: SessionOptions<'_>,
        mut emit: impl FnMut(AgentEvent) -> Result<(), RunError> + Send,
    ) -> Result<(), RunError> {
        let SessionOptions {
            id,
            limits,
            record,
            mode,
            ..
        } = options;

        let project = project
            .canonicalize()
            .map_err(|_| error("invalid_project"))?;
        if !self.check_consent(&project) {
            return Err(error("project_consent_required"));
        }
        let root = self
            .consent
            .state_root(&project, id.is_none())
            .map_err(|_| error("session_missing"))?;
        let vault = self.credentials.clone();
        let id = id.map(str::to_owned);
        let mut session =
            tokio::task::spawn_blocking(move || Session::open(&root, &*vault, id.as_deref()))
                .await
                .map_err(|_| error("session_failed"))??;
        let history = session.history()?;
        emit(AgentEvent::Session {
            id: session.id().into(),
        })?;
        let plan = crate::interaction::begin(&mut session, &options, &mut emit)?;
        let meter = Arc::new(Mutex::new(Meter::new(limits.usd_micros)));
        let reserve = Arc::clone(&meter);
        let settle = Arc::clone(&meter);
        let prices = PriceTable::default();
        let capture = record.map(|_| Capture::default());
        let log = RunLog {
            session: Arc::new(Mutex::new(session)),
            vault: self.credentials.clone(),
            example: capture.clone(),
        };
        let requests = log.clone();
        let cloud = self
            .checked_provider(
                project.clone(),
                prices.clone(),
                move |req| {
                    reserve
                        .lock()
                        .map_err(|_| ModelError::InvalidItem)?
                        .reserve(&prices, req)?;
                    requests.sent(req)
                },
                move |notice| {
                    if let Ok(mut m) = settle.lock() {
                        m.report(notice);
                    }
                },
            )
            .map_err(|_| error("provider_unavailable"))?;
        let (channel, mut inbox) = crate::interaction::Channel::new();
        let commands = Arc::new(crate::terminal::Commands::new(&project, log.clone())?);
        let gate = crate::terminal::Gate {
            commands: commands.clone(),
            mode,
            plan,
            channel: channel.clone(),
            available: Default::default(),
        };
        let services = Services {
            terminal: Some(Arc::new(gate)),
            discussion: Some(Arc::new(channel)),
            mode,
            plan,
            approved: options.approve_plan,
        };
        let recording = RecordingProvider(&cloud, log.clone());
        let receipts = || {
            meter
                .lock()
                .map(|mut m| m.receipts())
                .map_err(|_| error("meter_unavailable"))
        };
        let mut proposal = crate::interaction::Proposal::default();
        let result = {
            let output = Mutex::new(|event: AgentEvent| {
                if plan {
                    proposal.observe(&event);
                }
                if matches!(event, AgentEvent::Usage { .. }) {
                    for receipt in receipts()? {
                        emit(receipt)?;
                    }
                    Ok(())
                } else {
                    emit(event)
                }
            });
            let mut publish = |event| output.lock().map_err(|_| error("output_failed"))?(event);
            let work = drive_with_tools(
                &recording, &project, history, goal, limits, services, publish,
            );
            tokio::pin!(work);
            loop {
                tokio::select! {
                    result=&mut work=>break result,
                    Some(prompt)=inbox.recv()=>{
                        let answer=crate::interaction::present(prompt.event,options.user,&mut publish);
                        match answer{
                            Ok(value)=>{let _=prompt.reply.send(value);}
                            Err(e)=>break Err(e)
                        }
                    }
                }
            }
        };
        tokio::task::spawn_blocking(move || commands.shutdown())
            .await
            .map_err(|_| error("shutdown_failed"))??;
        for receipt in receipts()? {
            emit(receipt)?;
        }
        result?;
        if plan {
            let content = proposal.content();
            let key = log
                .vault
                .get(crate::access::NAME)
                .map_err(|_| error("credential_unavailable"))?;
            let safe = ievolve_store::redact::redact(&content, &key);
            log.session
                .lock()
                .map_err(|_| error("session_failed"))?
                .propose_plan(&safe)?;
        }

        if let (Some(c), Some(path)) = (capture, record) {
            c.save(path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) async fn drive(
    provider: &dyn ModelProvider,
    project: &Path,
    history: Option<ModelRequest>,
    goal: &str,
    limits: Limits,
    emit: impl FnMut(AgentEvent) -> Result<(), RunError> + Send,
) -> Result<(), RunError> {
    drive_with_tools(
        provider,
        project,
        history,
        goal,
        limits,
        Services::legacy(None),
        emit,
    )
    .await
}

struct Services {
    terminal: Option<Arc<dyn ievolve_tools::Terminal>>,
    discussion: Option<Arc<dyn ievolve_tools::Discussion>>,
    mode: crate::PermissionMode,
    plan: bool,
    approved: bool,
}

#[cfg(test)]
impl Services {
    fn legacy(terminal: Option<Arc<dyn ievolve_tools::Terminal>>) -> Self {
        Self {
            terminal,
            discussion: None,
            mode: crate::PermissionMode::ReadOnly,
            plan: false,
            approved: false,
        }
    }
}

#[cfg(test)]
pub(crate) async fn replay_interactive(
    provider: &dyn ModelProvider,
    project: &Path,
    goal: &str,
    plan: bool,
    history: Option<ModelRequest>,
    emit: impl FnMut(AgentEvent) -> Result<(), RunError> + Send,
) -> Result<(), RunError> {
    struct NoCommands;
    impl ievolve_tools::Terminal for NoCommands {
        fn perform(
            &self,
            _: &ievolve_core::ToolCall,
            _: ievolve_tools::TerminalAction,
        ) -> Result<ievolve_core::ToolOutput, RunError> {
            Err(error("unexpected_command"))
        }
    }
    let (channel, mut inbox) = crate::interaction::Channel::new();
    let approved = history.is_some();
    let services = Services {
        terminal: Some(Arc::new(NoCommands)),
        discussion: Some(Arc::new(channel)),
        mode: if plan {
            crate::PermissionMode::Auto
        } else if approved {
            crate::PermissionMode::Ask
        } else {
            crate::PermissionMode::ReadOnly
        },
        plan,
        approved,
    };
    let output = Mutex::new(emit);
    let mut publish = |event| output.lock().map_err(|_| error("output_failed"))?(event);
    let work = drive_with_tools(
        provider,
        project,
        history,
        goal,
        DEFAULT_LIMITS,
        services,
        publish,
    );
    tokio::pin!(work);
    loop {
        tokio::select! {
            result=&mut work=>return result,
            Some(prompt)=inbox.recv()=>{
                let answer=crate::interaction::present(prompt.event,None,&mut publish)?;
                let _=prompt.reply.send(answer);
            }
        }
    }
}

async fn drive_with_tools(
    provider: &dyn ModelProvider,
    project: &Path,
    history: Option<ModelRequest>,
    goal: &str,
    limits: Limits,
    services: Services,
    emit: impl FnMut(AgentEvent) -> Result<(), RunError> + Send,
) -> Result<(), RunError> {
    let mut tools = ievolve_tools::read_only(project)?;
    let introduction = if let Some(service) = services.terminal {
        tools.extend(ievolve_tools::terminal(service)?);
        include_str!("sandbox.md")
    } else {
        include_str!("read-only.md")
    };
    let permissions = if let Some(service) = services.discussion {
        tools.extend(ievolve_tools::discussion(service)?);
        include_str!("permissions.md")
    } else {
        ""
    };
    // Restored requests retain their original definitions. The kernel still
    // checks each schema byte before dispatching anything.
    if let Some(previous) = &history
        && matches!(previous.tools.len(), 2 | 4)
    {
        tools.truncate(previous.tools.len());
    }
    let guidance = [introduction, permissions, include_str!("evidence.md")]
        .concat()
        .replace("\r\n", "\n");
    let prices = PriceTable::default();
    let encode = |input| provider.encode(input).map_err(|_| error("invalid_input"));
    let mut request = match history {
        Some(previous) => previous,
        None => ModelRequest {
            model: DEFAULT_MODEL.into(),
            effort: DEFAULT_EFFORT.into(),
            tools: ievolve_kernel::definitions(&tools)?,
            items: vec![encode(NewInput::Guidance(guidance))?],
            max_output_tokens: 2048,
        },
    };
    let mode = match services.mode {
        crate::PermissionMode::ReadOnly => "Read-only mode. Do not request commands.",
        crate::PermissionMode::Ask => "Ask mode. Each command requires a separate approval.",
        crate::PermissionMode::Auto => {
            "Automatic mode. Stay within the sandbox and the user's limits."
        }
    };
    if !permissions.is_empty()
        && (services.plan
            || services.mode != crate::PermissionMode::ReadOnly
            || request.items.len() > 1)
    {
        let phase = if services.plan {
            "Plan mode. Inspect only. Commands have a read-only workspace. Use update_plan and present a plan for approval. Do not begin implementation."
        } else if services.approved {
            "The user approved the proposed plan. Begin the work."
        } else {
            ""
        };
        request.items.push(encode(NewInput::Guidance(format!(
            "Current permissions for this turn. {mode} {phase}"
        )))?);
    }
    let model = request.model.clone();
    request.items.push(encode(NewInput::User(goal.into()))?);
    ievolve_kernel::run(
        provider,
        &tools,
        request,
        limits,
        |tokens| prices.estimate(&model, tokens),
        emit,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use ievolve_model::{Recording, Replay};

    #[tokio::test]
    async fn recorded_plan_and_approved_follow_up() -> Result<(), Box<dyn std::error::Error>> {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
        let project = tempfile::tempdir()?;
        for file in ["cart.js", "cart.test.js", "package.json"] {
            let contents = std::fs::read_to_string(base.join("fixtures/js-cart").join(file))?;
            std::fs::write(project.path().join(file), contents.replace("\r\n", "\n"))?;
        }
        let plan = Recording::load(&base.join("replays/plan.json"))?;
        let last = plan.turns.last().ok_or("missing plan")?;
        let mut history = last.request.clone();
        history
            .items
            .extend(last.events.iter().filter_map(|e| match e {
                ievolve_core::ModelEvent::Item(i) => Some(i.clone()),
                _ => None,
            }));
        let replay = Replay::new(plan)?;
        let mut events = vec![];
        replay_interactive(&replay, project.path(),"Use update_plan once with the single step Inspect cart tests. Do not execute commands. Reply only with the plan text Inspect cart tests.",true,None,|e|{events.push(e);Ok(())}).await?;
        assert_eq!(replay.remaining()?, 0);
        assert!(events.contains(&AgentEvent::Plan(vec!["Inspect cart tests.".into()])));
        let next = Replay::new(Recording::load(&base.join("replays/plan-approved.json"))?)?;
        let mut output = String::new();
        replay_interactive(
            &next,
            project.path(),
            "Read cart.test.js and tell me only the expected total for two products. No commands.",
            false,
            Some(history),
            |e| {
                if let AgentEvent::Text(t) = e {
                    output.push_str(&t);
                }
                Ok(())
            },
        )
        .await?;
        assert_eq!(next.remaining()?, 0);
        assert_eq!(output, "520 cents.");
        Ok(())
    }

    #[tokio::test]
    async fn recorded_question_reads_the_example_and_accounts_for_cached_input()
    -> Result<(), Box<dyn std::error::Error>> {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
        let project = tempfile::tempdir()?;
        std::fs::create_dir(project.path().join("src"))?;
        for path in [".gitignore", "Cargo.toml", "src/lib.rs"] {
            let data = std::fs::read_to_string(base.join("fixtures/rust-count").join(path))?;
            std::fs::write(project.path().join(path), data.replace("\r\n", "\n"))?;
        }
        let recording = Recording::load(&base.join("replays/question.json"))?;
        let replay = Replay::new(recording)?;
        let mut events = Vec::new();
        drive(&replay, project.path(),None,"Use search to find count_lines, then use read to inspect its implementation and tests. Which file defines it, what kind of lines does it count, and what number does the first assertion expect? Answer only as: path | kind | number. Use the single word nonblank or all for kind.",DEFAULT_LIMITS,|e|{events.push(e); Ok(())}).await?;
        assert_eq!(replay.remaining()?, 0);
        let mut calls = Vec::new();
        let mut answer = String::new();
        let mut usage = Vec::new();
        for e in events {
            match e {
                AgentEvent::Text(s) => answer.push_str(&s),
                AgentEvent::ToolStarted { name, .. } => calls.push(name),
                AgentEvent::ToolFinished { ok, .. } => assert!(ok),
                AgentEvent::Usage { tokens, usd_micros } => usage.push((tokens.cached, usd_micros)),
                _ => {}
            }
        }
        assert_eq!(calls, ["search", "read"]);
        assert_eq!(answer, "src/lib.rs | nonblank | 2");
        assert_eq!(
            usage,
            [(0, Some(1486)), (1114, Some(283)), (1217, Some(318))]
        );
        Ok(())
    }

    #[tokio::test]
    async fn replay_sandboxed_line_count_without_launching_a_process()
    -> Result<(), Box<dyn std::error::Error>> {
        use ievolve_core::{ToolCall, ToolOutput};
        use ievolve_tools::{Terminal, TerminalAction};
        struct Example;
        impl Terminal for Example {
            fn perform(
                &self,
                call: &ToolCall,
                action: TerminalAction,
            ) -> Result<ToolOutput, RunError> {
                assert_eq!(call.name, "shell");
                assert_eq!(
                    action,
                    TerminalAction::Shell {
                        command: "wc -l < cart.js".into(),
                        background: false
                    }
                );
                let lines = include_str!("../../../tests/fixtures/js-cart/cart.js")
                    .lines()
                    .count();
                Ok(crate::terminal::update(
                    ievolve_sandbox::Update {
                        output: format!("{lines}\n"),
                        status: Some(0),
                    },
                    false,
                ))
            }
        }
        let project = tempfile::tempdir()?;
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
        let replay = Replay::new(Recording::load(&base.join("replays/shell.json"))?)?;
        let mut events = Vec::new();
        let goal = "Use the shell tool in the foreground once with the exact command wc -l < cart.js to count the source lines in cart.js. Reply only with the number from the command.";
        drive_with_tools(
            &replay,
            project.path(),
            None,
            goal,
            DEFAULT_LIMITS,
            Services::legacy(Some(Arc::new(Example))),
            |event| {
                events.push(event);
                Ok(())
            },
        )
        .await?;
        assert_eq!(replay.remaining()?, 0);
        assert!(events.contains(&AgentEvent::Text("3".into())));
        assert!(events.contains(&AgentEvent::ToolFinished {
            id: "fixture1".into(),
            ok: true
        }));
        Ok(())
    }
}
