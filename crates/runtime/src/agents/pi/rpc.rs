//! One Pi session, confined to the host's staged files and local model bridge.
use crate::agents::{Attempt, Controller};
use ievolve_sandbox::{Agent, Frame};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io, thread,
    time::Duration,
};

#[cfg(test)]
mod tests;

const MODEL: &str = "qwen3:1.7b";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Ready,
    State,
    Prompt,
    Starting,
    Running,
    Ended,
    Settled,
    Refused,
}

#[derive(Default)]
struct Session<'a> {
    goal: &'a str,
    files: &'a [(String, String)],
    phase: Phase,
    seen: BTreeSet<String>,
    reads: BTreeSet<String>,
    edits: BTreeMap<String, String>,
    pending: Option<Call>,
    model_seen: bool,
    responded: bool,
    bytes: usize,
    trace: Vec<Value>,
}

struct Call {
    detail: Value,
    approved: bool,
    after: Option<String>,
}

fn invalid() -> io::Error {
    io::Error::other("Invalid Pi RPC exchange")
}

fn id(value: &Value) -> io::Result<&str> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
        .ok_or_else(invalid)
}

impl Session<'_> {
    fn model(&mut self, body: &[u8], owner: &mut dyn Controller) -> io::Result<Vec<u8>> {
        if self.phase != Phase::Running
            || self.pending.is_some()
            || owner.cancelled()
            || body.len() > 1024 * 1024
        {
            return Err(invalid());
        }
        let message: Value = serde_json::from_slice(body)?;
        if message["model"] != MODEL
            || message["stream"] != true
            || !message["messages"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
            || owner.cancelled()
        {
            return Err(invalid());
        }
        let (status, reply) = owner.model(body);
        if status != 200 || owner.cancelled() || reply.len() > 1024 * 1024 {
            return Err(invalid());
        }
        let finish = reply
            .split(|&b| b == b'\n')
            .filter_map(|line| {
                let data: Value = serde_json::from_slice(line.strip_prefix(b"data:")?).ok()?;
                data["choices"][0]["finish_reason"]
                    .as_str()
                    .map(str::to_owned)
            })
            .next_back()
            .ok_or_else(invalid)?;
        self.responded = match finish.as_str() {
            "stop" => true,
            "tool_calls" => false,
            _ => return Err(invalid()),
        };
        self.model_seen = true;
        Ok(reply)
    }

    fn begin(&mut self, m: &Value, owner: &mut dyn Controller) -> io::Result<()> {
        let key = id(&m["toolCallId"])?;
        let tool = id(&m["toolName"])?;
        let args = &m["args"];
        let path = args["path"].as_str().ok_or_else(invalid)?;
        if !self.model_seen
            || self.pending.is_some()
            || !self.seen.insert(key.into())
            || m.get("parentToolCallId").is_some()
            || path.eq_ignore_ascii_case(crate::verification::CONFIG)
        {
            return Err(invalid());
        }
        let original = self
            .files
            .iter()
            .find(|(name, _)| name == path)
            .ok_or_else(invalid)?;
        let after = match tool {
            "read" if args == &json!({"path":path}) => None,
            "edit"
                if self.reads.contains(path) && args.as_object().is_some_and(|a| a.len() == 3) =>
            {
                let old = args["oldText"].as_str().ok_or_else(invalid)?;
                let new = args["newText"].as_str().ok_or_else(invalid)?;
                if old.is_empty() || old == new {
                    return Err(invalid());
                }
                let before = self.edits.get(path).unwrap_or(&original.1);
                let change = ievolve_tools::Change::Edit {
                    path: path.into(),
                    old_string: old.into(),
                    new_string: new.into(),
                };
                let bytes = change
                    .replacement(Some(before.as_bytes()))
                    .map_err(|_| invalid())?;
                let text = String::from_utf8(bytes).map_err(|_| invalid())?;
                ievolve_tools::Change::validate_write(path, &text).map_err(|_| invalid())?;
                Some(text)
            }
            _ => return Err(invalid()),
        };
        self.pending = Some(Call {
            detail: json!({"id":key,"tool":tool,"args":args}),
            approved: false,
            after,
        });
        owner.progress(&json!({"sessionUpdate":"tool_call","title":tool}));
        Ok(())
    }

    fn confirm(&mut self, m: &Value, owner: &mut dyn Controller) -> io::Result<Vec<Value>> {
        let key = id(&m["id"])?;
        if m["method"] != "confirm" || !self.seen.insert(key.into()) {
            return Err(invalid());
        }
        let detail: Value = serde_json::from_str(m["message"].as_str().ok_or_else(invalid)?)?;
        let reply = |confirmed: bool| json!({"type":"extension_ui_response","id":key,"confirmed":confirmed});
        match self.phase {
            Phase::Ready
                if m["title"] == "ievolve.ready"
                    && detail == json!({"version":1,"tools":["read","edit"]}) =>
            {
                self.phase = Phase::State;
                Ok(vec![reply(true), json!({"type":"get_state","id":"state"})])
            }
            Phase::Running if m["title"] == "ievolve.tool" => {
                let call = self.pending.as_mut().ok_or_else(invalid)?;
                if call.approved || call.detail != detail {
                    return Err(invalid());
                }
                call.approved = !owner.cancelled() && owner.approve(&detail) && !owner.cancelled();
                if !call.approved {
                    self.phase = Phase::Refused;
                }
                Ok(vec![reply(call.approved)])
            }
            _ => Err(invalid()),
        }
    }

    fn complete(&mut self, m: &Value, owner: &mut dyn Controller) -> io::Result<()> {
        let call = self.pending.as_ref().ok_or_else(invalid)?;
        if !call.approved
            || m["toolCallId"] != call.detail["id"]
            || m["toolName"] != call.detail["tool"]
            || m["isError"] != false
        {
            return Err(invalid());
        }
        let path = call.detail["args"]["path"]
            .as_str()
            .ok_or_else(invalid)?
            .to_owned();
        let pending = self.pending.take().ok_or_else(invalid)?;
        if let Some(after) = pending.after {
            self.reads.remove(&path);
            self.edits.insert(path, after);
        } else {
            self.reads.insert(path);
        }
        self.responded = false;
        owner.progress(
            &json!({"sessionUpdate":"tool_call_update","title":m["toolName"],"status":"completed"}),
        );
        Ok(())
    }

    // A crash between the approved replacement and its final event can leave
    // either the last confirmed bytes or the exact in-flight replacement.
    fn authorized(&self, changes: &[(String, String)]) -> bool {
        let exact = changes.iter().all(|(path, text)| {
            self.edits.get(path) == Some(text)
                || self.pending.as_ref().is_some_and(|call| {
                    call.approved
                        && call.detail["args"]["path"] == path.as_str()
                        && call.after.as_ref() == Some(text)
                })
        });
        exact
            && (self.phase != Phase::Settled
                || self.files.iter().all(|(name, original)| {
                    self.edits.get(name).is_none_or(|text| {
                        text == original
                            || changes
                                .iter()
                                .any(|(path, after)| path == name && after == text)
                    })
                }))
    }

    fn receive(&mut self, m: Value, owner: &mut dyn Controller) -> io::Result<Vec<Value>> {
        let len = m.to_string().len();
        self.bytes += len;
        if len > 1024 * 1024
            || self.bytes > 4 * 1024 * 1024
            || self.trace.len() >= 4096
            || owner.cancelled()
        {
            return Err(invalid());
        }
        let data = &m["data"];
        let model = &data["model"];
        self.trace.push(json!({"server":m}));
        match (self.phase, m["type"].as_str().ok_or_else(invalid)?) {
            (_, "extension_ui_request") => return self.confirm(&m, owner),
            (Phase::State, "response")
                if m["id"] == "state"
                    && m["command"] == "get_state"
                    && m["success"] == true
                    && model["provider"] == "ievolve"
                    && model["id"] == MODEL
                    && model["api"] == "openai-completions"
                    && model["baseUrl"] == "http://127.0.0.1:8080/v1"
                    && data["sessionFile"].is_null()
                    && data["isStreaming"] == false
                    && data["isCompacting"] == false
                    && data["autoCompactionEnabled"] == false
                    && data["messageCount"] == 0
                    && data["pendingMessageCount"] == 0 =>
            {
                id(&data["sessionId"])?;
                self.phase = Phase::Prompt;
                return Ok(vec![
                    json!({"type":"prompt","id":"task","message":self.goal}),
                ]);
            }
            (Phase::Prompt, "response")
                if m["id"] == "task"
                    && m["command"] == "prompt"
                    && m["success"] == true
                    && data["disposition"] == "started" =>
            {
                self.phase = Phase::Starting;
            }
            (Phase::Starting, "agent_start") => self.phase = Phase::Running,
            (Phase::Running, "tool_execution_start") => self.begin(&m, owner)?,
            (Phase::Running, "tool_execution_end") => self.complete(&m, owner)?,
            (Phase::Running, "message_update") => {
                let event = &m["assistantMessageEvent"];
                if event["type"] == "text_delta" {
                    let text = event["delta"].as_str().ok_or_else(invalid)?;
                    owner.progress(
                        &json!({"sessionUpdate":"agent_message_chunk","content":{"text":text}}),
                    );
                }
            }
            (Phase::Running, "message_end") => {
                if matches!(
                    m["message"]["stopReason"].as_str(),
                    Some("error" | "aborted" | "length")
                ) {
                    return Err(invalid());
                }
            }
            (
                Phase::Running,
                "turn_start" | "turn_end" | "message_start" | "tool_execution_update",
            ) => {}
            (Phase::Starting | Phase::Running | Phase::Ended, "entry_appended") => {}
            (Phase::Running, "agent_end")
                if self.responded && self.pending.is_none() && m["willRetry"] == false =>
            {
                let last = m["messages"]
                    .as_array()
                    .and_then(|v| v.last())
                    .ok_or_else(invalid)?;
                if last["role"] != "assistant"
                    || last["stopReason"] != "stop"
                    || last["provider"] != "ievolve"
                    || last["model"] != MODEL
                {
                    return Err(invalid());
                }
                self.phase = Phase::Ended;
            }
            (Phase::Ended, "agent_settled") if m["aborted"] == false => self.phase = Phase::Settled,
            _ => return Err(invalid()),
        }
        Ok(vec![])
    }

    fn exchange(
        &mut self,
        agent: &mut Agent,
        owner: &mut dyn Controller,
    ) -> io::Result<&'static str> {
        if self.goal.trim().is_empty() || self.goal.len() > 16384 || owner.task_mcp() {
            return Err(invalid());
        }
        loop {
            if owner.cancelled() {
                return Ok("cancelled");
            }
            match self.phase {
                Phase::Refused => return Ok("refused"),
                Phase::Settled => return Ok("end_turn"),
                _ => {}
            }
            match agent.poll()? {
                None => thread::sleep(Duration::from_millis(10)),
                Some(Frame::Finished | Frame::Mcp(_)) => return Err(invalid()),
                Some(Frame::Model(body)) => {
                    let reply = self.model(&body, owner)?;
                    if !owner.cancelled() {
                        agent.respond(200, &reply)?;
                    }
                }
                Some(Frame::Line(line)) => {
                    let message: Value = serde_json::from_slice(&line)?;
                    for reply in self.receive(message, owner)? {
                        if owner.cancelled() {
                            return Ok("cancelled");
                        }
                        agent.send(&serde_json::to_vec(&reply)?)?;
                        self.trace.push(json!({"client":reply}));
                    }
                }
            }
        }
    }
}

pub(in crate::agents) fn drive(
    mut agent: Agent,
    goal: &str,
    files: &[(String, String)],
    owner: &mut dyn Controller,
) -> io::Result<Attempt> {
    let mut session = Session {
        goal,
        files,
        ..Default::default()
    };
    let mut stop = session.exchange(&mut agent, owner).unwrap_or("interrupted");
    if owner.cancelled() {
        stop = "cancelled";
        let _ = agent.send(br#"{"type":"abort","id":"stop"}"#);
    }
    let (mut status, mut changes) = agent.finish(stop != "end_turn")?;
    if !session.authorized(&changes) {
        changes.clear();
        status.unsupported = true;
        stop = "interrupted";
    }
    Ok(Attempt {
        stop: stop.into(),
        trace: session.trace,
        status,
        changes,
    })
}
