//! Controller-side adapters for isolated external agents.
use ievolve_executors::Client;
pub(crate) mod brief;
pub mod codex;
pub mod dsh;
pub mod judge;
pub mod pi;
pub mod progress;
use ievolve_sandbox::{Agent, Frame, Update};
use serde_json::Value;
use std::{
    io, thread,
    time::{Duration, Instant},
};

pub trait Controller {
    /// An optional ceiling on memory and pack selection. It grants no access.
    fn selection(&self) -> Option<&ievolve_supervisor::TaskScope> {
        None
    }

    /// Only a task with a pending pack requirement can advertise this tool.
    fn record_evidence(&self) -> bool {
        false
    }
    /// A completed host-side read. True stops the attempt at a retry ceiling.
    fn original(&mut self, _id: &Value, _args: &Value, _found: bool) -> bool {
        false
    }
    fn task_mcp(&self) -> bool {
        false
    }
    fn mcp(&mut self, _message: &[u8]) -> io::Result<Vec<u8>> {
        Err(io::Error::other("Task MCP is disabled"))
    }
    /// An empty body represents a malformed request. Deny by default.
    fn model(&mut self, _body: &[u8]) -> (u16, Vec<u8>) {
        (403, vec![])
    }
    fn progress(&mut self, update: &Value);
    fn approve(&mut self, detail: &Value) -> bool;
    /// Return why a personal hook stops this call. Paths come from the agent.
    fn before_tool(&mut self, _tool: &str, _paths: &[&str]) -> Option<String> {
        None
    }
    /// Return why a personal hook withholds the result of this call.
    fn after_tool(&mut self, _tool: &str, _paths: &[&str], _ok: bool) -> Option<String> {
        None
    }
    fn cancelled(&self) -> bool;
}

pub struct Attempt {
    pub stop: String,
    pub trace: Vec<Value>,
    pub status: Update,
    pub changes: Vec<(String, String)>,
}
#[cfg(test)]
mod codex_trial;
#[cfg(test)]
mod tests;

/// Preserve the exchange and recover edits even on an interrupted or invalid turn.
/// The protocol stop reason carries no independent verification authority.
pub fn drive(mut agent: Agent, goal: &str, owner: &mut dyn Controller) -> io::Result<Attempt> {
    let (mut client, init) = Client::start(goal).map_err(io::Error::other)?;
    if owner.task_mcp() {
        client.enable_task_mcp();
    }
    let stop =
        exchange(&mut agent, &mut client, init, owner).unwrap_or_else(|_| "interrupted".into());
    let (status, changes) = agent.finish(stop != "end_turn")?;
    Ok(Attempt {
        stop,
        trace: client.trace().to_vec(),
        status,
        changes,
    })
}

fn exchange(
    agent: &mut Agent,
    client: &mut Client,
    init: Value,
    owner: &mut dyn Controller,
) -> io::Result<String> {
    agent.send(&serde_json::to_vec(&init)?)?;
    let mut cancelling = None;
    loop {
        if let Some(deadline) = cancelling {
            if Instant::now() >= deadline {
                return Ok("cancelled".into());
            }
        } else if owner.cancelled() {
            let Some(cancel) = client.cancel() else {
                return Ok("cancelled".into());
            };
            agent.send(&serde_json::to_vec(&cancel)?)?;
            cancelling = Some(Instant::now() + Duration::from_secs(2));
        }
        let Some(frame) = agent.poll()? else {
            thread::sleep(Duration::from_millis(10));
            continue;
        };
        match frame {
            Frame::Mcp(request) => agent.reply_mcp(&owner.mcp(&request)?)?,
            Frame::Model(body) => {
                let (status, reply) = owner.model(&body);
                agent.respond(status, &reply)?;
            }
            Frame::Finished => return Ok("interrupted".into()),
            Frame::Line(line) => {
                let step = client
                    .receive(serde_json::from_slice(&line)?, |detail| {
                        !owner.cancelled() && owner.approve(detail) && !owner.cancelled()
                    })
                    .map_err(io::Error::other)?;
                if let Some(update) = step.update {
                    owner.progress(&update);
                }
                if let Some(reply) = step.reply {
                    agent.send(&serde_json::to_vec(&reply)?)?;
                }
                if let Some(reason) = step.stop {
                    return Ok(reason);
                }
            }
        }
    }
}

pub use ievolve_netproxy::model::Model;
use ievolve_store::consent::{ConsentStore, Level};
use std::path::Path;

fn authorize(store: &ConsentStore, project: &Path, target: &str, live: bool) -> bool {
    let allow = live
        && !target.is_empty()
        && store.settings(project).is_ok_and(|scope| {
            target == "127.0.0.1"
                || scope.level != Level::Local
                    && scope.domains.contains(target)
                    && (target != "api.openai.com" || scope.openai)
        });
    let domain = if target.is_empty() { "invalid" } else { target };
    let result = if allow { "attempt" } else { "blocked" };
    crate::egress::record(store, project, "agent", domain, result).is_ok() && allow
}

impl crate::CloudAccess {
    /// The host selects one provider for the whole run. A cloud route also
    /// needs an exact project domain grant on each individual request.
    pub fn agent_request(
        &self,
        project: &Path,
        route: &Model<'_>,
        body: &[u8],
        deadline: Instant,
        cancelled: impl Fn() -> bool,
    ) -> (u16, Vec<u8>) {
        route.send(
            body,
            deadline.saturating_duration_since(Instant::now()),
            |target| {
                authorize(
                    &self.consent,
                    project,
                    target,
                    !cancelled() && Instant::now() < deadline,
                )
            },
            || cancelled() || Instant::now() >= deadline,
        )
    }
}
