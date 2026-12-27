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

pub struct Proposal {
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
mod recovery;
pub use recovery::Recovery;
mod review;
#[cfg(test)]
mod tests;
mod tools;
use ievolve_sandbox::Agent;
#[cfg(test)]
use review::overlay;
use std::collections::BTreeMap;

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
}
impl Controller for Worker<'_> {
    fn task_mcp(&self) -> bool {
        self.tools.is_some()
    }
    fn mcp(&mut self, message: &[u8]) -> io::Result<Vec<u8>> {
        self.tools
            .as_mut()
            .ok_or_else(|| io::Error::other("Task MCP disabled"))?
            .reply(message, self.user)
    }
    fn progress(&mut self, update: &Value) {
        self.user.progress(update)
    }
    fn approve(&mut self, detail: &Value) -> bool {
        self.user.approve(detail)
    }
    fn cancelled(&self) -> bool {
        self.failed || self.user.cancelled() || Instant::now() >= self.deadline
    }
    fn model(&mut self, body: &[u8]) -> (u16, Vec<u8>) {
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
    let env = BTreeMap::from([
        ("DSH_HOME".into(), "/home/user/dsh".into()),
        ("DSH_TELEMETRY_DISABLED".into(), "1".into()),
        (
            "IEVOLVE_DSH_ROUTE".into(),
            if cloud { "account" } else { "local" }.into(),
        ),
        ("IEVOLVE_LOCAL_TOKEN".into(), "local".into()),
    ]);
    if mcp {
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
        let audience = if codex || login.is_some() {
            Audience::Cloud
        } else {
            Audience::Local
        };
        let brief = Brief::prepare(self, &project, task.goal, &checks, audience)?;
        let tools = self.sandbox_tools(&project).map_err(io::Error::other)?;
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
        let mcp = owner.task_mcp();
        if pi && mcp {
            return Err(io::Error::other("Pi does not support task MCP."));
        }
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
        // Ensure encrypted recovery can be opened before giving the worker a copy.
        drop(self.project_store(&project).map_err(io::Error::other)?);
        let deadline = Instant::now() + task.limit;
        let server = if mcp {
            let destination = match target {
                Target::Local | Target::Pi => None,
                Target::Codex(_) => Some("api.openai.com"),
                Target::Dsh(_) => Some("api.deepseek.com"),
            };
            Some(tools::Tools::new(
                self,
                &project,
                &original,
                destination,
                deadline,
            ))
        } else {
            None
        };
        let agent = if pi {
            super::pi::launch(original.clone(), task.installation, task.limit)?
        } else if codex {
            super::codex::launch(original.clone(), task.installation, task.limit, mcp)?
        } else {
            launch(
                original.clone(),
                task.installation,
                task.limit,
                account.is_some(),
                mcp,
            )
            .map_err(|_| unavailable())?
        };
        let mut worker = Worker {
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
        };
        let mut attempt = if pi {
            super::pi::drive(agent, &brief.prompt, &original, &mut worker)?
        } else if codex {
            super::codex::drive(agent, &brief.prompt, &original, &mut worker)?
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
        } else if worker.failed {
            attempt.stop = "model_request_failed".into()
        } else if worker.cancelled() {
            attempt.stop = "cancelled".into()
        }
        let budget = crate::Limits {
            turns: worker.max_requests.min(crate::DEFAULT_LIMITS.turns),
            ..crate::DEFAULT_LIMITS
        };
        let usage = worker.usage;
        self.evaluate_agent(
            &project,
            original,
            attempt,
            usage,
            review::Checks {
                required: &checks,
                tools: &tools,
                deadline,
            },
        )?
        .receipt(
            self,
            if pi {
                "pi"
            } else if codex {
                "codex"
            } else {
                "dsh"
            },
        )?
        .preserve(
            self,
            task.goal,
            &checks,
            task.limit.as_secs(),
            deadline,
            budget,
        )
    }
}
