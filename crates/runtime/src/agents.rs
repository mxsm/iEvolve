//! Controller-side ACP exchange for one already confined process.
use ievolve_executors::Client;
use ievolve_sandbox::{Agent, Frame, Update};
use serde_json::Value;
use std::{
    io, thread,
    time::{Duration, Instant},
};

pub trait Controller {
    fn progress(&mut self, update: &Value);
    fn approve(&mut self, detail: &Value) -> bool;
    fn cancelled(&self) -> bool;
}

pub struct Attempt {
    pub stop: String,
    pub trace: Vec<Value>,
    pub status: Update,
    pub changes: Vec<(String, String)>,
}
#[cfg(test)]
mod tests;

/// Preserve the exchange and recover edits even on an interrupted or invalid turn.
/// The protocol stop reason carries no independent verification authority.
pub fn drive(mut agent: Agent, goal: &str, owner: &mut dyn Controller) -> io::Result<Attempt> {
    let (mut client, init) = Client::start(goal).map_err(io::Error::other)?;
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
