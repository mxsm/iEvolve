//! Evidence belongs to the worker's staged task and cannot decide acceptance.
use super::{Files, Value, hooks};
use crate::pack::{
    evidence::{Observations, Request, Source},
    inputs::{allowed, safe},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

#[derive(Clone, Default)]
pub(super) struct Citations(Arc<Mutex<State>>);

type Requirement = (String, String);

#[derive(Default)]
enum Outcome {
    #[default]
    Pending,
    Rejected(&'static str),
    Confirmed(&'static str),
    Unavailable,
}

impl Outcome {
    fn recorded(&self) -> bool {
        matches!(self, Self::Confirmed(_) | Self::Unavailable)
    }
}

#[derive(Default)]
struct State {
    requirements: BTreeMap<Requirement, Outcome>,
    results: Observations,
}

impl Citations {
    pub(super) fn require(&self, pack: &str, key: &str) {
        if let Ok(mut state) = self.0.lock() {
            state
                .requirements
                .entry((pack.into(), key.into()))
                .or_default();
        }
    }

    /// Only a successful release of staged text through task MCP reaches here.
    pub(super) fn observe(&self, id: &str, text: &str) {
        if let Ok(mut state) = self.0.lock() {
            state.results.released(id, text);
        }
    }

    /// The after-tool hook sees the expected result before we commit it.
    pub(super) fn can_record(&self, args: &Value, files: &Files) -> bool {
        self.0.lock().is_ok_and(|state| {
            state
                .check(&args.to_string(), files, false)
                .is_some_and(|(_, outcome)| outcome.recorded())
        })
    }

    pub(super) fn record(&self, args: &Value, files: &Files) -> bool {
        self.0
            .lock()
            .is_ok_and(|mut state| state.record(&args.to_string(), files, false))
    }

    pub(super) fn result(&self, pack: &str, key: &str) -> Option<(&'static str, &'static str)> {
        let state = self.0.lock().ok()?;
        match state.requirements.get(&(pack.into(), key.into()))? {
            Outcome::Pending => None,
            Outcome::Rejected(source) => Some((source, "rejected")),
            Outcome::Confirmed(source) => Some((source, "confirmed")),
            Outcome::Unavailable => Some(("unavailable", "unverified")),
        }
    }

    /// The driver has already validated one completed protocol exchange. Ignore
    /// appended MCP logs and extract only this worker's last assistant reply.
    pub(super) fn finish(&self, agent: &str, trace: &[Value], files: &Files) {
        let Ok(mut state) = self.0.lock() else { return };
        if state.requirements.is_empty() {
            return;
        }
        let answer = match agent {
            "dsh" => dsh(trace, files, &mut state.results),
            "codex" => codex(trace, files, &mut state.results),
            "pi" => pi(trace, files, &mut state.results),
            _ => None,
        };
        if let Some(answer) = answer {
            for line in answer.lines() {
                if let Some(raw) = line.strip_prefix("record_evidence ") {
                    state.record(raw, files, agent == "pi");
                }
            }
        }
    }
}

impl State {
    fn check(&self, raw: &str, files: &Files, pi: bool) -> Option<(Requirement, Outcome)> {
        let request = Request::arguments(raw).ok()?;
        let key = (request.pack, request.key);
        if self.requirements.get(&key)?.recorded() {
            return None;
        }
        let reference = &request.reference;
        let quote = &request.quote;
        let (source, matched) = match request.source {
            Source::File => (
                "file",
                staged(files, reference, pi).is_some_and(|text| text.contains(quote)),
            ),
            Source::Tool => ("tool", self.results.contains(reference, quote)),
            Source::Unavailable => return Some((key, Outcome::Unavailable)),
        };
        let outcome = if matched {
            Outcome::Confirmed(source)
        } else {
            Outcome::Rejected(source)
        };
        Some((key, outcome))
    }

    fn record(&mut self, raw: &str, files: &Files, pi: bool) -> bool {
        let Some((key, outcome)) = self.check(raw, files, pi) else {
            return false;
        };
        let recorded = outcome.recorded();
        self.requirements.insert(key, outcome);
        recorded
    }
}

// The worker may see less than the verification snapshot. Pi also restricts
// its read tool in guard.js. Never probe a live path supplied by a worker.
fn staged<'a>(files: &'a Files, path: &str, pi: bool) -> Option<&'a str> {
    if !allowed(path)
        || pi
            && path.split('/').any(|part| {
                part.starts_with('.') || part.eq_ignore_ascii_case(crate::verification::CONFIG)
            })
    {
        return None;
    }
    let (_, text) = files.iter().find(|(name, _)| name == path)?;
    safe(text).then_some(text)
}

fn dsh(trace: &[Value], files: &Files, results: &mut Observations) -> Option<String> {
    let start = trace
        .iter()
        .rposition(|row| row["from"] == "client" && row["message"]["method"] == "session/prompt")?;
    let prompt = &trace[start]["message"];
    let session = prompt["params"]["sessionId"].as_str()?;
    let mut reads = BTreeSet::new();
    let mut id = None;
    let mut answer = String::new();
    for row in &trace[start + 1..] {
        if row["from"] != "agent" {
            continue;
        }
        let message = &row["message"];
        if message.get("method").is_none() && message["id"] == prompt["id"] {
            return (message["result"]["stopReason"] == "end_turn").then_some(answer);
        }
        if message["method"] != "session/update"
            || message.get("id").is_some()
            || message["params"]["sessionId"] != session
        {
            continue;
        }
        let update = &message["params"]["update"];
        let content = &update["content"];
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") if content["type"] == "text" => {
                let current = update["messageId"].as_str();
                if current != id {
                    answer.clear();
                    id = current;
                }
                answer.push_str(content["text"].as_str()?);
            }
            Some("tool_call") => {
                answer.clear();
                if update["title"] == "read"
                    && let Some(call) = update["toolCallId"].as_str()
                    && let Some(name) = update["rawInput"]["file_path"].as_str()
                    && let Some(path) = hooks::relative(name)
                    && staged(files, &path, false).is_some()
                {
                    reads.insert(call);
                }
            }
            Some("tool_call_update") => {
                answer.clear();
                if let Some(call) = update["toolCallId"].as_str()
                    && matches!(update["status"].as_str(), Some("completed" | "failed"))
                    && reads.remove(call)
                    && update["status"] == "completed"
                    && let Some([block]) = content.as_array().map(Vec::as_slice)
                    && block["type"] == "content"
                    && block["content"]["type"] == "text"
                    && let Some(text) = block["content"]["text"].as_str()
                {
                    results.released(call, text);
                }
            }
            Some("user_message_chunk" | "agent_thought_chunk") => answer.clear(),
            _ => {}
        }
    }
    None
}

fn codex(trace: &[Value], files: &Files, results: &mut Observations) -> Option<String> {
    let start = trace
        .iter()
        .rposition(|row| row["client"]["method"] == "turn/start")?;
    let request = &trace[start]["client"];
    let thread = request["params"]["threadId"].as_str()?;
    let turn = trace[start + 1..].iter().find_map(|row| {
        let reply = &row["server"];
        (reply["id"] == request["id"])
            .then(|| reply["result"]["turn"]["id"].as_str())
            .flatten()
    })?;
    let mut answer = None;
    for (i, row) in trace.iter().enumerate().skip(start + 1) {
        let message = &row["server"];
        let p = &message["params"];
        if p["threadId"] != thread {
            continue;
        }
        if message["method"] == "turn/completed" && p["turn"]["id"] == turn {
            return (p["turn"]["status"] == "completed")
                .then_some(answer)
                .flatten();
        }
        if p["turnId"] != turn {
            continue;
        }
        match message["method"].as_str() {
            Some("item/tool/call") => {
                answer = None;
                // A dynamic tool call is answered synchronously by the host.
                // Only use that reply, never the server's copy of the output.
                let reply = &trace.get(i + 1)?["client"];
                let result = &reply["result"];
                if p["tool"] == "read_original"
                    && p["namespace"].is_null()
                    && let Some(call) = p["callId"].as_str()
                    && let Some(path) = p["arguments"]["path"].as_str()
                    && staged(files, path, false).is_some()
                    && message.get("id").is_some()
                    && reply["id"] == message["id"]
                    && result["success"] == true
                    && let Some([block]) = result["contentItems"].as_array().map(Vec::as_slice)
                    && block["type"] == "inputText"
                    && let Some(text) = block["text"].as_str()
                {
                    results.released(call, text);
                }
            }
            Some("item/started") => answer = None,
            Some("item/completed") => {
                let item = &p["item"];
                answer = if item["type"] == "agentMessage" && item["phase"] == "final_answer" {
                    Some(item["text"].as_str()?.to_owned())
                } else {
                    None
                };
            }
            _ => {}
        }
    }
    None
}

// Pi's final message can contain text blocks. A compact trace can omit the
// content and retain just the deltas of the last completed assistant message.
fn pi_text(message: &Value, deltas: Option<String>) -> Option<String> {
    if message["role"] != "assistant" || message["stopReason"] != "stop" {
        return None;
    }
    let Some(content) = message.get("content") else {
        return deltas;
    };
    let mut answer = String::new();
    for block in content.as_array()? {
        if block["type"] == "text" {
            answer.push_str(block["text"].as_str()?);
        }
    }
    Some(answer)
}

fn pi(trace: &[Value], files: &Files, results: &mut Observations) -> Option<String> {
    let start = trace
        .iter()
        .rposition(|row| row["server"]["type"] == "agent_start")?;
    let mut read = None;
    let mut deltas = String::new();
    let mut answer = None;
    for row in &trace[start + 1..] {
        let event = &row["server"];
        match event["type"].as_str() {
            Some("turn_start" | "message_start") => {
                deltas.clear();
                answer = None;
            }
            Some("message_update") if event["assistantMessageEvent"]["type"] == "text_delta" => {
                deltas.push_str(event["assistantMessageEvent"]["delta"].as_str()?);
            }
            Some("message_end") => {
                answer = pi_text(&event["message"], Some(std::mem::take(&mut deltas)));
            }
            Some("tool_execution_start") => {
                answer = None;
                deltas.clear();
                read = if event["toolName"] == "read"
                    && let Some(path) = event["args"]["path"].as_str()
                    && staged(files, path, true).is_some()
                {
                    event["toolCallId"].as_str()
                } else {
                    None
                };
            }
            Some("tool_execution_end") => {
                if let Some(call) = read.take()
                    && event["toolName"] == "read"
                    && event["toolCallId"] == call
                    && event["isError"] == false
                    && let Some([block]) = event["result"]["content"].as_array().map(Vec::as_slice)
                    && block["type"] == "text"
                    && let Some(text) = block["text"].as_str()
                {
                    results.released(call, text);
                }
            }
            Some("agent_end") if event["willRetry"] == false => {
                return pi_text(event["messages"].as_array()?.last()?, answer);
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    type Test = Result<(), Box<dyn std::error::Error>>;
    const FILE: &str = "# Delivery settings\n[client]\nretries = 2\ntimeout = 10\n";

    fn task() -> Citations {
        let task = Citations::default();
        task.require("compat", "clients");
        task
    }

    fn claim(source: &str, reference: &str, quote: &str) -> Value {
        json!({"pack":"compat","key":"clients","source":source,
               "reference":reference,"quote":quote,"reason":""})
    }

    #[test]
    fn a_pinned_key_needs_an_exact_safe_quote_in_the_visible_snapshot() {
        let record = task();
        let mcp = record.clone();
        let mut files = vec![("clients.txt".into(), "legacy\r\n支持 v1".into())];
        let args = claim("file", "clients.txt", "legacy\r\n支持 v1");
        for (field, value) in [
            ("pack", json!("other")),
            ("key", json!("other")),
            ("quote", json!("legacy\n支持 v1")),
            ("quote", json!(" ")),
            ("quote", json!("x".repeat(4097))),
            ("passed", json!(true)),
            ("reference", json!("../clients.txt")),
            ("source", json!({"file":null})),
            ("reason", json!("extra")),
        ] {
            let mut invalid = args.clone();
            invalid[field] = value;
            assert!(!mcp.record(&invalid, &files));
        }
        for (name, text) in [
            (".env", "visible"),
            ("secrets/config", "visible"),
            ("data", "visible [REDACTED]"),
            ("key.txt", "visible -----BEGIN PRIVATE KEY-----"),
        ] {
            files.push((name.into(), text.into()));
            assert!(!mcp.record(&claim("file", name, "visible"), &files));
        }
        assert!(!mcp.record(&args, &vec![]));
        assert_eq!(
            record.result("compat", "clients"),
            Some(("file", "rejected"))
        );
        assert!(mcp.can_record(&args, &files));
        assert_eq!(
            record.result("compat", "clients"),
            Some(("file", "rejected"))
        );
        assert!(mcp.record(&args, &files));
        record.require("compat", "clients");
        assert!(!mcp.record(&args, &files));
        assert_eq!(
            record.result("compat", "clients"),
            Some(("file", "confirmed"))
        );
        assert_eq!(task().result("compat", "clients"), None);
    }

    #[test]
    fn unavailable_requires_a_reason_and_cannot_be_replaced() {
        let record = task();
        let mut args = claim("unavailable", "", "");
        for reason in ["", " ", "reason\n", "[REDACTED]", &"x".repeat(4097)] {
            args["reason"] = json!(reason);
            assert!(!record.record(&args, &vec![]));
        }
        args["reason"] = json!("No examples available.");
        assert!(record.record(&args, &vec![]));
        record.observe("r", "v1");
        assert!(!record.record(&claim("tool", "r", "v1"), &vec![]));
        assert_eq!(
            record.result("compat", "clients"),
            Some(("unavailable", "unverified"))
        );
    }

    #[test]
    fn only_recent_released_tool_results_in_this_task_count() {
        let record = task();
        let args = claim("tool", "r", "v1");
        assert!(!record.record(&args, &vec![]));
        record.observe("r", "v1 [REDACTED]");
        record.observe("r", &format!("v1{}", "x".repeat(65536)));
        assert!(!record.record(&args, &vec![]));
        record.observe("r", "v1");
        for i in 0..128 {
            record.observe(&i.to_string(), "v2");
        }
        assert!(!record.record(&args, &vec![]));
        let latest = claim("tool", "127", "v2");
        assert!(!task().record(&latest, &vec![]));
        assert!(record.record(&latest, &vec![]));
        assert_eq!(
            record.result("compat", "clients"),
            Some(("tool", "confirmed"))
        );
    }

    #[test]
    fn dsh_uses_only_the_last_message_in_this_prompt_and_successful_read() -> Test {
        let mut fixture: Value = serde_json::from_str(include_str!(
            "../../../../../tests/fixtures/acp/dsh-local.json"
        ))?;
        let trace = fixture["messages"].as_array_mut().ok_or("messages")?;
        let files = vec![("client.ini".into(), FILE.into())];
        let line = format!(
            "record_evidence {}",
            claim("tool", "toolCall1", "3: retries = 2")
        );
        let last = trace
            .iter()
            .position(|row| {
                row["message"]["params"]["update"]["sessionUpdate"] == "agent_message_chunk"
            })
            .ok_or("final")?;
        let mut earlier = trace[last].clone();
        earlier["message"]["params"]["update"]["messageId"] = json!("prior");
        earlier["message"]["params"]["update"]["content"]["text"] = json!(line);
        trace.insert(last, earlier);
        let check = |trace: &[Value]| {
            let record = task();
            record.finish("dsh", trace, &files);
            record.result("compat", "clients")
        };
        assert_eq!(check(trace), None);
        let mut chunk = trace[last + 1].clone();
        trace[last + 1]["message"]["params"]["update"]["content"]["text"] = json!(&line[..4]);
        chunk["message"]["params"]["update"]["content"]["text"] = json!(&line[4..]);
        trace.insert(last + 2, chunk);
        assert_eq!(check(trace), Some(("tool", "confirmed")));
        let read = trace
            .iter_mut()
            .find(|row| {
                let update = &row["message"]["params"]["update"];
                update["sessionUpdate"] == "tool_call_update" && update["toolCallId"] == "toolCall1"
            })
            .ok_or("read")?;
        read["message"]["params"]["update"]["status"] = json!("failed");
        assert_eq!(check(trace), Some(("tool", "rejected")));
        Ok(())
    }

    #[test]
    fn pi_ignores_prompt_tool_and_prior_turn_text() -> Test {
        let mut fixture: Value =
            serde_json::from_str(include_str!("../../../../../tests/fixtures/pi/cart.json"))?;
        let trace = fixture["exchange"].as_array_mut().ok_or("exchange")?;
        let files = vec![("cart.py".into(), "return a - b".into())];
        let line = format!("record_evidence {}", claim("file", "cart.py", "a - b"));
        let delta = json!({"server":{"type":"message_update","assistantMessageEvent":{
            "type":"text_delta","delta":format!("\n{line}\n")}}});
        let first = trace
            .iter()
            .position(|row| row["server"]["type"] == "turn_start")
            .ok_or("turn")?;
        trace.insert(first + 1, delta.clone());
        for row in &mut *trace {
            if row["client"]["type"] == "prompt" {
                row["client"]["message"] = json!(line);
            } else if row["server"]["type"] == "tool_execution_end" {
                row["server"]["result"] = json!({"content":[{"type":"text","text":line}]});
            }
        }
        let record = task();
        record.finish("pi", trace, &files);
        assert_eq!(record.result("compat", "clients"), None);
        let last = trace
            .iter()
            .rposition(|row| row["server"]["type"] == "message_end")
            .ok_or("end")?;
        trace.insert(last, delta);
        record.finish("pi", trace, &files);
        assert_eq!(
            record.result("compat", "clients"),
            Some(("file", "confirmed"))
        );
        Ok(())
    }

    #[test]
    fn pi_prefers_the_final_assistant_content_and_never_probes_hidden_files() {
        let files = vec![
            ("cart.py".into(), "return a - b".into()),
            (".hidden/x".into(), "private".into()),
            ("ievolve-checks.json".into(), "check".into()),
        ];
        let check = |path: &str, quote: &str| {
            let line = format!("record_evidence {}", claim("file", path, quote));
            let trace = [
                json!({"server":{"type":"agent_start"}}),
                json!({"server":{"type":"agent_end","willRetry":false,"messages":[
                    {"role":"assistant","stopReason":"stop","content":[{"type":"text","text":line}]}
                ]}}),
                json!({"server":{"type":"agent_settled","aborted":false}}),
            ];
            let record = task();
            record.finish("pi", &trace, &files);
            record.result("compat", "clients")
        };
        assert_eq!(check("cart.py", "a - b"), Some(("file", "confirmed")));
        assert_eq!(check(".hidden/x", "private"), Some(("file", "rejected")));
        assert_eq!(
            check("ievolve-checks.json", "check"),
            Some(("file", "rejected"))
        );
    }

    #[test]
    fn codex_checks_turn_phase_and_the_host_read_reply() -> Test {
        let mut trace: Vec<Value> = serde_json::from_str(include_str!(
            "../../../../../tests/fixtures/acp/codex-brief.json"
        ))?;
        let files = vec![("client.ini".into(), FILE.into())];
        let line = format!(
            "record_evidence {}",
            claim("tool", "example-7", "retries = 2")
        );
        let check = |trace: &[Value]| {
            let record = task();
            record.finish("codex", trace, &files);
            record.result("compat", "clients")
        };
        for row in &mut trace {
            let item = &row["server"]["params"]["item"];
            if item["phase"] == "commentary" || item["type"] == "userMessage" {
                row["server"]["params"]["item"]["text"] = json!(line);
            }
        }
        assert_eq!(check(&trace), None);
        let last = trace
            .iter()
            .rposition(|row| row["server"]["method"] == "item/completed")
            .ok_or("final")?;
        trace[last]["server"]["params"]["item"]["text"] = json!(line);
        assert_eq!(check(&trace), Some(("tool", "confirmed")));
        let read = trace
            .iter_mut()
            .find(|row| row["client"]["result"]["success"] == true)
            .ok_or("read")?;
        read["client"]["result"]["success"] = json!(false);
        assert_eq!(check(&trace), Some(("tool", "rejected")));
        trace[last]["server"]["params"]["turnId"] = json!("unrelated");
        assert_eq!(check(&trace), None);
        Ok(())
    }
}
