//! A single ACP turn. Only the controller can satisfy permission requests.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, PartialEq, thiserror::Error)]
pub enum Error {
    #[error("invalid ACP response")]
    Protocol,
    #[error("ACP output exceeds the session limit")]
    Limit,
    #[error("agent rejected the request")]
    Rejected,
}
type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Limit {
    Enforced,
    Observed,
    Unknown,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Limits {
    pub time: Limit,
    pub turns: Limit,
    pub tokens: Limit,
    pub cost: Limit,
}

#[derive(Debug, PartialEq)]
enum Phase {
    Initialize,
    New,
    Prompt,
    Cancelling,
    End,
}
pub struct Client {
    phase: Phase,
    goal: String,
    session: String,
    trace: Vec<Value>,
    bytes: usize,
    task_mcp: bool,
}

#[derive(Debug, Default)]
pub struct Step {
    pub reply: Option<Value>,
    pub update: Option<Value>,
    pub stop: Option<String>,
}
#[cfg(test)]
mod tests;
impl Client {
    pub fn start(goal: &str) -> Result<(Self, Value)> {
        if goal.trim().is_empty() || goal.len() > 16384 {
            return Err(Error::Limit);
        }
        let mut client = Self {
            phase: Phase::Initialize,
            goal: goal.into(),
            session: String::new(),
            trace: vec![],
            bytes: 0,
            task_mcp: false,
        };
        let init = json!({"jsonrpc":"2.0","method":"initialize","id":1,"params":{"protocolVersion":1,"clientCapabilities":{},"clientInfo":{"name":"ievolve","version":env!("CARGO_PKG_VERSION")}}});
        client.keep("client", &init)?;
        Ok((client, init))
    }
    fn keep(&mut self, from: &str, message: &Value) -> Result<()> {
        self.bytes += message.to_string().len();
        if self.bytes > 4 * 1024 * 1024 || self.trace.len() >= 4096 {
            return Err(Error::Limit);
        }
        self.trace.push(json!({"from":from,"message":message}));
        Ok(())
    }
    pub fn enable_task_mcp(&mut self) {
        self.task_mcp = true;
    }
    pub fn trace(&self) -> &[Value] {
        &self.trace
    }
    pub fn cancel(&mut self) -> Option<Value> {
        if self.phase != Phase::Prompt {
            return None;
        }
        self.phase = Phase::Cancelling;
        let msg =
            json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":self.session}});
        self.keep("client", &msg).ok()?;
        Some(msg)
    }

    /// Advisory requests never confer host filesystem or terminal access.
    pub fn receive(
        &mut self,
        message: Value,
        approve: impl FnOnce(&Value) -> bool,
    ) -> Result<Step> {
        self.keep("agent", &message)?;
        if message["jsonrpc"] != "2.0" || self.phase == Phase::End {
            return Err(Error::Protocol);
        }
        let mut step = Step::default();
        if let Some(method) = message["method"].as_str() {
            let params = &message["params"];
            let scoped = matches!(self.phase, Phase::Prompt | Phase::Cancelling)
                && params["sessionId"] == self.session;
            match (method, message.get("id")) {
                ("session/request_permission", Some(id)) if scoped => {
                    let outcome = self.permission(params, approve);
                    step.reply =
                        Some(json!({"jsonrpc":"2.0","id":id,"result":{"outcome":outcome}}));
                }
                ("session/request_permission", _) => return Err(Error::Protocol),
                (_, Some(id)) => {
                    step.reply = Some(
                        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not supported"}}),
                    )
                }
                ("session/update", None) if scoped => step.update = Some(params["update"].clone()),
                _ => {}
            }
        } else {
            if message.get("error").is_some() {
                return Err(Error::Rejected);
            }
            let result = &message["result"];
            match (&self.phase, message["id"].as_u64()) {
                (Phase::Initialize, Some(1)) if result["protocolVersion"] == 1 => {
                    self.phase = Phase::New;
                    let tools = if self.task_mcp {
                        json!([{"name":"ievolve","command":"/usr/bin/python3","args":["-I","-S","-B","/tmp/ievolve-mcp.py"],"env":[]}])
                    } else {
                        json!([])
                    };
                    step.reply = Some(
                        json!({"jsonrpc":"2.0","method":"session/new","params":{"cwd":"/workspace","mcpServers":tools},"id":2}),
                    );
                }
                (Phase::New, Some(2)) => {
                    self.session = result["sessionId"]
                        .as_str()
                        .filter(|id| !id.is_empty() && id.len() <= 512)
                        .ok_or(Error::Protocol)?
                        .into();
                    self.phase = Phase::Prompt;
                    step.reply = Some(
                        json!({"jsonrpc":"2.0","method":"session/prompt","params":{"sessionId":self.session,"prompt":[{"type":"text","text":self.goal}]},"id":3}),
                    );
                }
                (Phase::Prompt | Phase::Cancelling, Some(3)) => {
                    let stop = result["stopReason"].as_str().ok_or(Error::Protocol)?;
                    step.stop = Some(
                        if self.phase == Phase::Cancelling {
                            "cancelled"
                        } else {
                            stop
                        }
                        .into(),
                    );
                    self.phase = Phase::End;
                }
                _ => return Err(Error::Protocol),
            }
        }
        if let Some(reply) = &step.reply {
            self.keep("client", reply)?;
        }
        Ok(step)
    }

    fn permission(&self, params: &Value, approve: impl FnOnce(&Value) -> bool) -> Value {
        let cancel = json!({"outcome":"cancelled"});
        if self.phase != Phase::Prompt || !params["toolCall"].is_object() {
            return cancel;
        }
        let Some(options) = params["options"].as_array() else {
            return cancel;
        };
        let mut ids = std::collections::HashSet::new();
        for option in options {
            let Some(id) = option["optionId"].as_str() else {
                return cancel;
            };
            if id.is_empty() || !ids.insert(id) {
                return cancel;
            }
        }
        let find = |kind: &str| options.iter().find(|o| o["kind"] == kind);
        let option = if find("allow_once").is_some() && approve(&params["toolCall"]) {
            find("allow_once")
        } else {
            find("reject_once")
        };
        option.map_or(
            cancel,
            |o| json!({"outcome":"selected","optionId":o["optionId"]}),
        )
    }
}
