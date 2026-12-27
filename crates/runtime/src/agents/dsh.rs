//! A single isolated DSH task and its independently checked proposal.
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
                event["usage"]["total_tokens"].as_u64()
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
            || !self.brief.permitted(self.access, self.project)
        {
            self.failed = true;
        }
        let route = match &self.account {
            None => super::Model::Ollama,
            Some(a) => super::Model::DshAccount { token: &a.token },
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

fn launch(files: Files, folder: &str, limit: Duration, cloud: bool) -> io::Result<Agent> {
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
    Agent::open_proxied(files, &args, &env, &[folder.to_owned()], limit)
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
        self.run_dsh(project, task, owner, None)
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
        self.run_dsh(project, task, owner, Some(login))
    }

    fn run_dsh(
        &self,
        project: &Path,
        task: Task<'_>,
        owner: &mut dyn Controller,
        login: Option<Login<'_>>,
    ) -> io::Result<Proposal> {
        let project = project.canonicalize()?;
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
                "Choose an isolated Linux program directory with Node and DSH.",
            ));
        }
        let checks = review::checks(&project, &task.checks)?;
        let audience = if login.is_some() {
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
        } else {
            launch_request["local_memory_ids"] =
                Value::Array(brief.entries.iter().map(|e| e.id.into()).collect());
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
        let agent = launch(
            original.clone(),
            task.installation,
            task.limit,
            account.is_some(),
        )
        .map_err(|_| unavailable())?;
        let mut worker = Worker {
            account,
            max_requests: login.map_or(u32::MAX, |l| l.requests),
            access: self,
            brief: &brief,
            user: owner,
            project: &project,
            deadline,
            usage: Usage::default(),
            failed: false,
        };
        let mut attempt = super::drive(agent, &brief.prompt, &mut worker)?;
        match attempt.status.status {
            Some(78) => {
                return Err(io::Error::other(
                    "DSH 0.3.0-rc.4 and Node 24.24.0 are required. Check the isolated installation.",
                ));
            }
            Some(79) => {
                return Err(io::Error::other(
                    "DSH effective profile changed. Session uploads, telemetry and feedback must be disabled.",
                ));
            }
            _ => {}
        }
        if worker.failed {
            attempt.stop = "model_request_failed".into()
        } else if worker.cancelled() {
            attempt.stop = "cancelled".into()
        }
        let budget = crate::Limits {
            turns: worker.max_requests.min(crate::DEFAULT_LIMITS.turns),
            ..crate::DEFAULT_LIMITS
        };
        self.verify_agent(
            &project,
            original,
            attempt,
            worker.usage,
            review::Checks {
                required: &checks,
                tools: &tools,
                deadline,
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
