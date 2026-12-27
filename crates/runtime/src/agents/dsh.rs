//! A single isolated local DSH task and its independently checked proposal.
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

struct Local<'a> {
    access: &'a CloudAccess,
    brief: &'a Brief,
    user: &'a mut dyn Controller,
    project: &'a Path,
    deadline: Instant,
    usage: Usage,
    failed: bool,
}
impl Controller for Local<'_> {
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
        if !self.brief.permitted(self.access, self.project) {
            self.failed = true;
        }
        let reply = self.access.agent_request(
            self.project,
            &super::Model::Ollama,
            body,
            self.deadline,
            || self.cancelled(),
        );
        self.usage.observe(&reply.1);
        self.failed |= reply.0 != 200;
        reply
    }
}

fn launch(files: Files, folder: &str, limit: Duration) -> io::Result<Agent> {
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
        let brief = Brief::prepare(self, &project, task.goal, &checks, Audience::Local)?;
        let tools = self.sandbox_tools(&project).map_err(io::Error::other)?;
        if !owner.approve(&serde_json::json!({"program":task.installation,"read_only":true,
            "action":"Run DSH on a disposable project copy with local Ollama, then run these sandbox checks",
            "checks":checks,"check_tool_folders":tools,"local_memory_ids":brief.entries.iter().map(|e|e.id).collect::<Vec<_>>()})) || owner.cancelled(){
            return Err(io::Error::other("Launch denied"));
        }
        if !ievolve_netproxy::model::local_ready(|h| {
            super::authorize(&self.consent, &project, h, !owner.cancelled())
        }) {
            return Err(io::Error::other(
                "Start local Ollama with the tested qwen3:1.7b weights. No cloud fallback.",
            ));
        }
        let original = review::snapshot(&project)?;
        if review::checks(&project, &task.checks)? != checks {
            return Err(io::Error::other("Project checks changed"));
        }
        if !brief.permitted(self, &project) {
            return Err(io::Error::other("Project memory changed before launch"));
        }
        let deadline = Instant::now() + task.limit;
        let agent =
            launch(original.clone(), task.installation, task.limit).map_err(|_| unavailable())?;
        let mut local = Local {
            access: self,
            brief: &brief,
            user: owner,
            project: &project,
            deadline,
            usage: Usage::default(),
            failed: false,
        };
        let mut attempt = super::drive(agent, &brief.prompt, &mut local)?;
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
        if local.failed {
            attempt.stop = "model_request_failed".into()
        } else if local.cancelled() {
            attempt.stop = "cancelled".into()
        }
        self.verify_agent(
            &project,
            original,
            attempt,
            local.usage,
            review::Checks {
                required: &checks,
                tools: &tools,
                deadline,
            },
        )
    }
}
