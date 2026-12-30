//! Shared launch, model budget and independent verification for external agents.
use super::{Attempt, Controller, brief::Brief, judge::TestChanges};
use crate::CloudAccess;
use ievolve_core::{Check, CheckResult, Verdict};
use ievolve_executors::{Limit, Limits};
use ievolve_store::memory::Audience;
use serde_json::Value;
use std::{
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub const DSH_VERSION: &str = "0.3.0-rc.4";
pub const NODE_VERSION: &str = "v24.24.0";
pub const LOCAL_LIMITS: Limits = Limits {
    time: Limit::Enforced,
    turns: Limit::Observed,
    tokens: Limit::Observed,
    cost: Limit::Enforced,
};
#[derive(Clone, Copy)]
pub struct Login<'a> {
    pub home: &'a Path,
    pub requests: u32,
}

#[derive(Clone, Copy)]
enum Target<'a> {
    Local,
    Pi,
    Dsh(Login<'a>),
    Codex(u32),
}

pub struct Task<'a> {
    pub installation: &'a str,
    pub goal: &'a str,
    pub limit: Duration,
    pub checks: Vec<Check>,
}

#[derive(Default, Debug, PartialEq)]
pub struct Usage {
    pub requests: u32,
    pub total_tokens: Option<u64>,
}

type Files = Vec<(String, String)>;

/// Match every proposal to exactly the same staged source and acceptance commands.
pub(crate) struct ComparisonBase {
    files: Files,
    tools: Vec<String>,
}

impl ComparisonBase {
    pub(crate) fn load(access: &CloudAccess, project: &Path) -> io::Result<Self> {
        Ok(Self {
            files: review::snapshot(project)?,
            tools: access.sandbox_tools(project).map_err(io::Error::other)?,
        })
    }
    pub(crate) fn current(&self, access: &CloudAccess, project: &Path) -> bool {
        review::snapshot(project).is_ok_and(|files| files == self.files)
            && access
                .sandbox_tools(project)
                .is_ok_and(|tools| tools == self.tools)
    }
    pub(crate) fn matches(&self, proposal: &Proposal, checks: &[Check]) -> bool {
        let complete = |results: &[CheckResult]| {
            results.iter().map(|r| &r.check).eq(checks.iter())
                && results.iter().all(|r| r.verdict != Verdict::NotVerified)
        };
        proposal.original == self.files
            && !checks.is_empty()
            && complete(&proposal.results)
            && proposal.changed_results.as_deref().is_none_or(complete)
    }
}

pub struct Proposal {
    /// Capture collection separately from cancellation of later verification.
    #[cfg(feature = "learning")]
    collected: bool,
    verification: review::Verification,
    pack_events: Vec<ievolve_core::PackEvent>,
    pub id: String,
    /// Results with the original version of every existing test.
    pub results: Vec<CheckResult>,
    /// Results with the agent's version, when it changed existing tests or
    /// added test settings. These never decide the verdict on their own.
    pub changed_results: Option<Vec<CheckResult>>,
    pub tests: TestChanges,
    pub usage: Usage,
    attempt: Attempt,
    project: PathBuf,
    original: Files,
    verdict: Verdict,
    depends_on_tests: bool,
}
mod account;
#[cfg(feature = "learning")]
mod citations;
mod hooks;
#[cfg(feature = "learning")]
mod packs;
mod recovery;
#[cfg(feature = "learning")]
mod retries;
pub use recovery::Recovery;
mod review;
#[cfg(test)]
mod tests;
mod tools;
use ievolve_sandbox::Agent;
#[cfg(test)]
use review::overlay;
use std::collections::BTreeMap;

#[cfg(test)]
pub(crate) fn example_proposal(
    access: &CloudAccess,
    project: &Path,
    task: Task<'_>,
    agent: &str,
    valid: bool,
) -> io::Result<Proposal> {
    let field = if valid { "quantity\n" } else { "cents\n" };
    example_changes(
        access,
        project,
        task,
        agent,
        vec![("field.txt".into(), field.into())],
    )
}

#[cfg(test)]
pub(crate) fn example_changes(
    access: &CloudAccess,
    project: &Path,
    task: Task<'_>,
    agent: &str,
    changes: Files,
) -> io::Result<Proposal> {
    access
        .evaluate_agent(
            project,
            review::snapshot(project)?,
            Attempt {
                stop: "end_turn".into(),
                trace: vec![],
                status: ievolve_sandbox::Update {
                    output: String::new(),
                    status: Some(0),
                    unsupported: false,
                },
                changes,
            },
            Usage::default(),
            review::Checks {
                required: &task.checks,
                tools: &[],
                deadline: Instant::now() + task.limit,
            },
        )?
        .receipt(access, agent)?
        .preserve(
            access,
            task.goal,
            &task.checks,
            task.limit.as_secs(),
            Instant::now() + task.limit,
            crate::DEFAULT_LIMITS,
        )
}

impl Usage {
    fn observe(&mut self, response: &[u8]) {
        let count = response
            .split(|b| *b == b'\n')
            .filter_map(|line| {
                let data = line.strip_prefix(b"data:")?;
                let event: Value = serde_json::from_slice(data).ok()?;
                if event["type"] == "response.completed" {
                    event["response"]["usage"]["total_tokens"].as_u64()
                } else {
                    event["usage"]["total_tokens"].as_u64()
                }
            })
            .next_back();
        let prior = if self.requests == 0 {
            Some(0)
        } else {
            self.total_tokens
        };
        self.requests += 1;
        self.total_tokens = prior.zip(count).and_then(|(a, b)| a.checked_add(b));
    }
}

struct Worker<'a> {
    #[cfg(feature = "learning")]
    packs: packs::Packs,
    account: Option<account::Account>,
    tools: Option<tools::Tools<'a>>,
    codex: bool,
    max_requests: u32,
    access: &'a CloudAccess,
    brief: &'a Brief,
    user: &'a mut dyn Controller,
    project: &'a Path,
    deadline: Instant,
    usage: Usage,
    failed: bool,
    hooks: Option<hooks::Hooks>,
    /// Calls the agent received in the last reply, until their results are due.
    calls: Vec<hooks::Call>,
    failures: std::collections::BTreeSet<String>,
    /// Why a hook ended the run.
    halted: Option<String>,
}

impl Worker<'_> {
    /// The agent has run the last calls. Judge them before the model can see
    /// the results. Successful edits wait for the finished proposal.
    fn settle(&mut self) {
        let Some(hooks) = &mut self.hooks else {
            return;
        };
        for call in std::mem::take(&mut self.calls) {
            let ok = !self.failures.contains(&call.id);
            if self.halted.is_none() && (call.tool == "read" || !ok) {
                self.halted = hooks.after(&call.tool, &[call.path], ok, self.user);
            }
        }
    }

    /// DSH and Pi run a call as soon as they receive it, so hold back the
    /// whole reply if a hook vetoes one of them.
    fn screen(&mut self, reply: &[u8]) {
        let Some(hooks) = &mut self.hooks else {
            return;
        };
        let Some(calls) = hooks::calls(reply) else {
            self.halted = Some("The host cannot tell which file the agent would use.".into());
            return;
        };
        for call in &calls {
            self.halted = hooks.before(&call.tool, std::slice::from_ref(&call.path), self.user);
            if self.halted.is_some() {
                return;
            }
        }
        self.calls = calls;
    }
}

/// Resolve every path before a guard sees it. An unknown one must not pass.
fn resolve(paths: &[&str]) -> Option<Vec<String>> {
    paths.iter().map(|path| hooks::relative(path)).collect()
}

impl Controller for Worker<'_> {
    fn record_evidence(&self) -> bool {
        self.tools.as_ref().is_some_and(tools::Tools::has_evidence)
    }
    #[cfg(feature = "learning")]
    fn original(&mut self, id: &Value, args: &Value, found: bool) -> bool {
        self.packs.original(id, args, found)
    }
    fn task_mcp(&self) -> bool {
        self.tools.is_some()
    }
    fn mcp(&mut self, message: &[u8]) -> io::Result<Vec<u8>> {
        self.tools
            .as_mut()
            .ok_or_else(|| io::Error::other("Task MCP disabled"))?
            .reply(message, self.user, self.hooks.as_mut())
    }
    fn progress(&mut self, update: &Value) {
        #[cfg(feature = "learning")]
        self.packs.progress(update);
        if update["sessionUpdate"] == "tool_call_update"
            && update["status"] == "failed"
            && let Some(id) = update["toolCallId"].as_str()
        {
            self.failures.insert(id.to_owned());
        }
        self.user.progress(update)
    }
    fn before_tool(&mut self, tool: &str, paths: &[&str]) -> Option<String> {
        let hooks = self.hooks.as_mut()?;
        match resolve(paths) {
            Some(paths) => hooks.before(tool, &paths, self.user),
            None => Some("The path is outside the project.".into()),
        }
    }
    fn after_tool(&mut self, tool: &str, paths: &[&str], ok: bool) -> Option<String> {
        let hooks = self.hooks.as_mut()?;
        match resolve(paths) {
            Some(paths) => hooks.after(tool, &paths, ok, self.user),
            None => Some("The path is outside the project.".into()),
        }
    }
    fn approve(&mut self, detail: &Value) -> bool {
        self.user.approve(detail)
    }
    fn cancelled(&self) -> bool {
        #[cfg(feature = "learning")]
        if self.packs.stopped {
            return true;
        }
        self.failed
            || self.halted.is_some()
            || self.user.cancelled()
            || Instant::now() >= self.deadline
    }
    fn model(&mut self, body: &[u8]) -> (u16, Vec<u8>) {
        self.guarded(|worker| worker.relay(body))
    }
}

impl Worker<'_> {
    /// No result that a hook vetoes reaches the model, and no vetoed call
    /// reaches an agent that would run it.
    fn guarded(&mut self, relay: impl FnOnce(&mut Self) -> (u16, Vec<u8>)) -> (u16, Vec<u8>) {
        self.settle();
        if self.halted.is_some() {
            return (403, vec![]);
        }
        let reply = relay(self);
        if !self.codex && !self.failed {
            self.screen(&reply.1);
            if self.halted.is_some() {
                return (403, vec![]);
            }
        }
        reply
    }

    fn relay(&mut self, body: &[u8]) -> (u16, Vec<u8>) {
        #[cfg(feature = "learning")]
        if self.packs.stopped || !self.packs.current(self.access, self.project) {
            self.failed = true;
            return (403, vec![]);
        }
        if self.usage.requests >= self.max_requests
            || self
                .account
                .as_ref()
                .is_some_and(|account| !account.current())
            || self.tools.as_ref().is_some_and(|t| !t.current())
            || !self.brief.permitted(self.access, self.project)
        {
            self.failed = true;
        }
        let openai;
        let route = if self.codex {
            let Ok(key) = self.access.credentials.get(crate::access::NAME) else {
                self.failed = true;
                super::authorize(&self.access.consent, self.project, "api.openai.com", false);
                return (403, vec![]);
            };
            openai = key;
            super::Model::Codex {
                key: &openai,
                task_mcp: self.tools.is_some(),
                record_evidence: self.record_evidence(),
            }
        } else if let Some(account) = &self.account {
            super::Model::DshAccount {
                token: &account.token,
            }
        } else {
            super::Model::Ollama
        };
        let reply = self
            .access
            .agent_request(self.project, &route, body, self.deadline, || {
                self.cancelled()
            });
        self.usage.observe(&reply.1);
        self.failed |= reply.0 != 200;
        reply
    }
}

fn launch(
    files: Files,
    folder: &str,
    limit: Duration,
    cloud: bool,
    mcp: bool,
    evidence: bool,
) -> io::Result<Agent> {
    let args = [
        "/usr/bin/python3",
        "-I",
        "-S",
        "-B",
        "-c",
        include_str!("dsh/start.py"),
        folder,
        DSH_VERSION,
        NODE_VERSION,
        include_str!("dsh/patch.json"),
    ]
    .map(String::from);
    let mut env = BTreeMap::from([
        ("DSH_HOME".into(), "/home/user/dsh".into()),
        ("DSH_TELEMETRY_DISABLED".into(), "1".into()),
        (
            "IEVOLVE_DSH_ROUTE".into(),
            if cloud { "account" } else { "local" }.into(),
        ),
        ("IEVOLVE_LOCAL_TOKEN".into(), "local".into()),
    ]);
    if mcp {
        if evidence {
            env.insert("IEVOLVE_DSH_RECORD_EVIDENCE".into(), "1".into());
        }
        Agent::open_task(files, &args, &env, &[folder.to_owned()], limit, false)
    } else {
        Agent::open_proxied(files, &args, &env, &[folder.to_owned()], limit)
    }
}

impl CloudAccess {
    /// Run on a blocking thread. Only the interactive host can approve the
    /// read-only installation and the original list of sandbox checks.
    pub fn local_dsh(
        &self,
        project: &Path,
        task: Task<'_>,
        owner: &mut dyn Controller,
    ) -> io::Result<Proposal> {
        self.run_agent(project, task, owner, Target::Local)
    }

    /// Pi has no host execution mode or alternate model route.
    pub fn local_pi(
        &self,
        project: &Path,
        task: Task<'_>,
        owner: &mut dyn Controller,
    ) -> io::Result<Proposal> {
        self.run_agent(project, task, owner, Target::Pi)
    }

    pub fn signed_dsh(
        &self,
        project: &Path,
        task: Task<'_>,
        owner: &mut dyn Controller,
        login: Login<'_>,
    ) -> io::Result<Proposal> {
        if !(1..=8).contains(&login.requests) {
            return Err(io::Error::other("Select a limit of 1 to 8 model requests"));
        }
        self.run_agent(project, task, owner, Target::Dsh(login))
    }

    pub fn codex(
        &self,
        project: &Path,
        task: Task<'_>,
        owner: &mut dyn Controller,
        requests: u32,
    ) -> io::Result<Proposal> {
        if !(1..=8).contains(&requests) {
            return Err(io::Error::other("Select a limit of 1 to 8 model requests"));
        }
        self.run_agent(project, task, owner, Target::Codex(requests))
    }

    fn personal_hooks(
        &self,
        project: &Path,
        key: &secrecy::SecretString,
    ) -> io::Result<crate::hooks::Settings> {
        crate::hooks::load(self.consent.config_root(), project, key).map_err(|_| {
            io::Error::other("Invalid personal hooks. Correct or remove hooks.json in your iEvolve settings folder.")
        })
    }

    fn run_agent(
        &self,
        project: &Path,
        task: Task<'_>,
        owner: &mut dyn Controller,
        target: Target<'_>,
    ) -> io::Result<Proposal> {
        let codex = matches!(target, Target::Codex(_));
        let pi = matches!(target, Target::Pi);
        let login = if let Target::Dsh(login) = target {
            Some(login)
        } else {
            None
        };
        let max_requests = match target {
            Target::Local => u32::MAX,
            Target::Pi => 8,
            Target::Dsh(login) => login.requests,
            Target::Codex(n) => n,
        };
        let project = project.canonicalize()?;
        #[cfg(feature = "learning")]
        let _foreground = self.foreground(&project)?;
        if task.limit.is_zero()
            || task.limit > Duration::from_secs(3600)
            || review::clean(task.goal) != task.goal
            || ievolve_executors::Client::start(task.goal).is_err()
        {
            return Err(io::Error::other("Invalid task or time limit"));
        }
        if !ievolve_sandbox::HAS_LINUX_BRIDGE {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "External agents require the Linux command sandbox.",
            ));
        }
        let unavailable =
            || io::Error::other("External agents disabled. Run ievolve sandbox check.");
        ievolve_sandbox::self_check().map_err(|_| unavailable())?;
        if !ievolve_sandbox::unusable_tools(&[task.installation.to_owned()])
            .map_err(|_| unavailable())?
            .is_empty()
        {
            return Err(io::Error::other(
                "Choose an isolated Linux program directory for this agent.",
            ));
        }
        let checks = review::checks(&project, &task.checks)?;
        if owner.selection().is_some() && checks != task.checks {
            return Err(io::Error::other("Project checks changed"));
        }
        let audience = if codex || login.is_some() {
            Audience::Cloud
        } else {
            Audience::Local
        };
        let brief = Brief::selected(
            self,
            &project,
            task.goal,
            &checks,
            audience,
            owner.selection(),
        )?;
        let tools = self.sandbox_tools(&project).map_err(io::Error::other)?;
        // A veto can reach a cloud model, so check its text against the key.
        let hook_key = if codex {
            self.credentials.redaction_key().unwrap_or_default()
        } else {
            "".into()
        };
        let hook_settings = self.personal_hooks(&project, &hook_key)?;
        let mut launch_request = serde_json::json!({
            "program":task.installation,"read_only":true,
            "action":"Run DSH on a disposable project copy with local Ollama, then run these sandbox checks",
            "checks":checks,"check_tool_folders":tools,
            "on_failure":"Save the goal, checks, limits and supported changes in encrypted project storage.",
        });
        if let Some(login) = login {
            launch_request["action"] = "Allow paid DeepSeek inference with the dedicated DSH account. Send the task, project context, file contents and listed references to api.deepseek.com. Run the checks independently.".into();
            launch_request["profile"] = login.home.to_string_lossy().into_owned().into();
            launch_request["max_requests"] = login.requests.into();
            launch_request["model"] = "deepseek-flash".into();
            launch_request["references_for_this_provider_only"] =
                Value::Array(brief.entries.iter().map(super::brief::reference).collect());
        } else if codex {
            launch_request["action"]="Allow paid OpenAI inference with the stored API key. Send the task, staged file names, requested text, project context and listed references to api.openai.com. The host runs the checks independently.".into();
            launch_request["model"] = "gpt-5.4-mini".into();
            launch_request["max_requests"] = max_requests.into();
            launch_request["references_for_this_provider_only"] =
                Value::Array(brief.entries.iter().map(super::brief::reference).collect());
        } else {
            if pi {
                launch_request["action"]="Use pinned Pi in a disposable sandbox with local Ollama. Approve each read or edit separately. The host runs the checks independently.".into();
                launch_request["model"] = crate::LOCAL_MODEL.into();
                launch_request["max_requests"] = max_requests.into();
            }
            launch_request["local_memory_ids"] =
                Value::Array(brief.entries.iter().map(|e| e.id.into()).collect());
        }
        if hook_settings.enabled() {
            launch_request["personal_hooks"] = hook_settings.names().into();
        }
        let mcp = owner.task_mcp();
        if pi && mcp {
            return Err(io::Error::other("Pi does not support task MCP."));
        }
        let agent_name = if pi {
            "pi"
        } else if codex {
            "codex"
        } else {
            "dsh"
        };
        #[cfg(feature = "learning")]
        let (brief, packs) = {
            let mut brief = brief;
            let mut packs = packs::Packs::selected(
                self,
                &project,
                task.goal,
                agent_name,
                mcp,
                owner.selection(),
            )?;
            packs.prepare(&mut brief, &mut launch_request)?;
            (brief, packs)
        };
        if mcp {
            launch_request["task_mcp"]="Search project references, submit outside candidates if collection is enabled and request a one-time release of staged text.".into();
        }
        if !owner.approve(&launch_request) || owner.cancelled() {
            return Err(io::Error::other("Launch denied"));
        }
        let allowed = |h: &str| super::authorize(&self.consent, &project, h, !owner.cancelled());
        let account = if let Some(login) = login {
            let account = account::Account::open(&project, login.home)?;
            #[cfg(unix)]
            if !account.separate(task.installation, &tools) {
                return Err(io::Error::other(
                    "Keep the DSH account outside all sandbox mounts.",
                ));
            }
            if !ievolve_netproxy::model::dsh_ready(&account.token, allowed) {
                return Err(io::Error::other(
                    "Check the project grant for api.deepseek.com, the DSH sign-in and access to deepseek-flash.",
                ));
            }
            Some(account)
        } else if codex {
            if !self.consent.settings(&project).is_ok_and(|g| {
                g.openai && g.level != super::Level::Local && g.domains.contains("api.openai.com")
            }) {
                return Err(io::Error::other(
                    "Codex needs project grants for openai and api.openai.com.",
                ));
            }
            self.credentials
                .get(crate::access::NAME)
                .map_err(io::Error::other)?;
            None
        } else {
            if !ievolve_netproxy::model::local_ready(allowed) {
                return Err(io::Error::other(
                    "Start local Ollama with the tested qwen3:1.7b weights. No cloud fallback.",
                ));
            }
            None
        };
        let original = review::snapshot(&project)?;
        if review::checks(&project, &task.checks)? != checks {
            return Err(io::Error::other("Project checks changed"));
        }
        if !brief.permitted(self, &project) {
            return Err(io::Error::other("Project memory changed before launch"));
        }
        #[cfg(feature = "learning")]
        if !packs.current(self, &project) {
            return Err(io::Error::other("Pack selection changed before launch"));
        }
        // Ensure encrypted recovery can be opened before giving the worker a copy.
        drop(self.project_store(&project).map_err(io::Error::other)?);
        let deadline = Instant::now() + task.limit;
        if hook_settings.repository_hooks {
            hooks::notice(
                owner,
                "Ignored repository hooks. Only user settings can enable sandbox hooks.",
            );
        }
        let mut hooks = hook_settings.enabled().then(|| {
            hooks::Hooks::new(
                hook_settings,
                hook_key,
                tools.clone(),
                deadline,
                original.clone(),
            )
        });
        if let Some(reason) = hooks.as_mut().and_then(|hooks| hooks.start(owner)) {
            return Err(io::Error::other(format!(
                "A personal hook stopped the run. {reason}"
            )));
        }
        // Verification and publication keep using the complete snapshot.
        let shown = if pi {
            super::pi::visible(&original)
        } else if codex {
            super::codex::visible(&original)
        } else {
            original.clone()
        };
        #[cfg(feature = "learning")]
        let shown = packs.visible(shown);
        let server = if mcp {
            let destination = match target {
                Target::Local | Target::Pi => None,
                Target::Codex(_) => Some("api.openai.com"),
                Target::Dsh(_) => Some("api.deepseek.com"),
            };
            Some(tools::Tools::new(
                self,
                &project,
                &shown,
                destination,
                deadline,
            ))
        } else {
            None
        };
        #[cfg(feature = "learning")]
        let server = server.map(|tools| packs.attach(tools));
        let agent = if pi {
            super::pi::launch(shown.clone(), task.installation, task.limit)?
        } else if codex {
            super::codex::launch(shown.clone(), task.installation, task.limit, mcp)?
        } else {
            launch(
                shown.clone(),
                task.installation,
                task.limit,
                account.is_some(),
                mcp,
                server.as_ref().is_some_and(tools::Tools::has_evidence),
            )
            .map_err(|_| unavailable())?
        };
        let mut worker = Worker {
            #[cfg(feature = "learning")]
            packs,
            tools: server,
            account,
            max_requests,
            codex,
            access: self,
            brief: &brief,
            user: owner,
            project: &project,
            deadline,
            usage: Usage::default(),
            failed: false,
            hooks,
            calls: vec![],
            failures: Default::default(),
            halted: None,
        };
        let mut attempt = if pi {
            super::pi::drive(agent, &brief.prompt, &shown, &mut worker)?
        } else if codex {
            super::codex::drive(agent, &brief.prompt, &shown, &mut worker)?
        } else {
            super::drive(agent, &brief.prompt, &mut worker)?
        };
        if let Some(service) = worker.tools.take() {
            attempt.trace.extend(service.log);
        }
        match attempt.status.status {
            Some(78) if pi => {
                return Err(io::Error::other(
                    "Expected the pinned Pi 1.12.0 Linux x86-64 installation with only pi, package.json and the two theme files.",
                ));
            }
            Some(78) if codex => {
                return Err(io::Error::other(
                    "Expected the tested Codex 0.137.0 Linux x86-64 binary in its own directory.",
                ));
            }
            Some(78) => {
                return Err(io::Error::other(
                    "DSH 0.3.0-rc.4 and Node 24.24.0 are required. Check the isolated installation.",
                ));
            }
            Some(79) if !pi && !codex => {
                return Err(io::Error::other(
                    "DSH effective profile changed. Session uploads, telemetry and feedback must be disabled.",
                ));
            }
            _ => {}
        }
        if worker.user.cancelled() {
            attempt.stop = "cancelled".into()
        } else if worker.halted.is_some() {
            attempt.stop = hooks::STOPPED.into()
        } else if worker.failed {
            attempt.stop = "model_request_failed".into()
        } else if worker.cancelled() {
            attempt.stop = "cancelled".into()
        }
        let budget = crate::Limits {
            turns: worker.max_requests.min(crate::DEFAULT_LIMITS.turns),
            ..crate::DEFAULT_LIMITS
        };
        #[cfg(feature = "learning")]
        let mut packs = std::mem::take(&mut worker.packs);
        #[cfg(feature = "learning")]
        if packs.stopped {
            attempt.stop = "pack_retry_limit".into();
        }
        let usage = std::mem::take(&mut worker.usage);
        let mut hooks = worker.hooks.take();
        let mut halted = worker.halted.take();
        drop(worker);
        if let Some(hooks) = &mut hooks {
            halted = halted.or(hooks.finish(&mut attempt, owner));
        }
        if let Some(reason) = halted {
            hooks::notice(owner, &format!("Stopped by a personal hook. {reason}"));
        }
        let verification = || review::Checks {
            required: &checks,
            tools: &tools,
            deadline,
        };
        let mut proposal =
            self.evaluate_cancellable(&project, original, attempt, usage, verification(), &|| {
                owner.cancelled()
            })?;
        #[cfg(feature = "learning")]
        packs.finish(self, &mut proposal, &shown, &verification(), owner)?;
        if let Some(hooks) = &mut hooks
            && proposal.verdict() != Verdict::Passed
            && !owner.cancelled()
            && !proposal.expired()
        {
            hooks.failed(&proposal.attempt().changes, owner);
        }
        proposal.stop_if_needed(owner.cancelled());
        let proposal = proposal.receipt(self, agent_name)?;
        #[cfg(feature = "learning")]
        packs.record_trials(self, &proposal)?;
        proposal.preserve(
            self,
            task.goal,
            &checks,
            task.limit.as_secs(),
            deadline,
            budget,
        )
    }
}
