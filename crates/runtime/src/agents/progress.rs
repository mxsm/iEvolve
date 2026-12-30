//! Shared, display-only translation of external worker updates. Raw arguments,
//! worker IDs, thought chunks and hook output never enter progress records.
use ievolve_core::{AgentEvent, Verdict, WorkerProgress};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashMap, fmt};

const LIMIT: usize = 256;

#[derive(Default)]
pub struct ProgressStream {
    emitted: usize,
    next: u32,
    calls: HashMap<String, Call>,
    unkeyed: Option<Call>,
    used: Option<u64>,
}

#[derive(Clone, Copy)]
struct Call {
    number: u32,
    last: Option<WorkerProgress>,
}

impl Call {
    fn update(&mut self, status: &str) -> Option<WorkerProgress> {
        use WorkerProgress::*;
        if matches!(self.last, Some(Completed(_) | Failed(_) | Cancelled(_))) {
            return None;
        }
        let event = match status {
            "pending" | "in_progress" | "running" | "inProgress" => Running(self.number),
            "completed" | "success" => Completed(self.number),
            "failed" | "error" => Failed(self.number),
            "cancelled" | "canceled" | "declined" | "interrupted" => Cancelled(self.number),
            _ => return None,
        };
        (self.last.replace(event) != Some(event)).then_some(event)
    }
}

impl ProgressStream {
    /// One stream per attempt. Text stays on the normal, separately masked
    /// conversation path. Metadata saturation cannot suppress a final answer.
    pub fn observe(&mut self, update: &Value) -> Option<AgentEvent> {
        let event = update["sessionUpdate"].as_str()?;
        if event == "agent_message_chunk" {
            let text = update["content"]["text"].as_str()?;
            return (!text.is_empty()).then(|| AgentEvent::Text(text.into()));
        }
        if self.emitted > LIMIT {
            return None;
        }
        let record = self.classify(event, update)?;
        self.emitted += 1;
        Some(AgentEvent::Worker(if self.emitted > LIMIT {
            WorkerProgress::Limited
        } else {
            record
        }))
    }

    fn classify(&mut self, event: &str, update: &Value) -> Option<WorkerProgress> {
        use WorkerProgress::*;
        let id = match &update["toolCallId"] {
            Value::Null => None,
            Value::String(id) if (1..=128).contains(&id.len()) => Some(id),
            _ => return None,
        };
        Some(match event {
            "tool_call" => {
                if id.is_some_and(|key| self.calls.contains_key(key)) {
                    return None;
                }
                self.next += 1;
                let call = Call {
                    number: self.next,
                    last: None,
                };
                if let Some(key) = id {
                    self.calls.insert(key.clone(), call);
                } else {
                    // Older serial adapters do not identify individual calls.
                    self.unkeyed = Some(call);
                }
                match update["title"].as_str() {
                    Some("read" | "read_file" | "read_range" | "read_original") => {
                        Read(call.number)
                    }
                    Some(
                        "search" | "search_scope" | "web_search" | "webSearch" | "grep" | "find",
                    ) => Search(call.number),
                    Some("write" | "edit" | "apply_patch" | "fileChange" | "Proposed patch") => {
                        Edit(call.number)
                    }
                    Some("shell" | "bash" | "commandExecution" | "run_check") => {
                        Command(call.number)
                    }
                    _ => Tool(call.number),
                }
            }
            "tool_call_update" => {
                let call = match id {
                    Some(key) => self.calls.get_mut(key)?,
                    None => self.unkeyed.as_mut()?,
                };
                call.update(update["status"].as_str()?)?
            }
            "usage_update" => {
                // A cumulative gauge is neither a charge nor an increment.
                let tokens = update["used"].as_u64()?;
                if self.used.replace(tokens) == Some(tokens) {
                    return None;
                }
                Usage(tokens)
            }
            "hook" => {
                let title = update["title"].as_str()?;
                if title.starts_with("Stopped by a personal hook.")
                    || title.contains(" block: ")
                    || title.ends_with(" stopped")
                {
                    HookBlocked
                } else if title.ends_with(" allow") {
                    HookAllowed
                } else if title.contains(" warn: ") {
                    HookWarning
                } else if title.contains(" add_check ")
                    || title.starts_with("Supplementary hook check ")
                {
                    HookCheck
                } else if title.starts_with("Ignored repository hooks.") {
                    HookIgnored
                } else {
                    Hook
                }
            }
            "pack" => Pack,
            _ => return None,
        })
    }
}

/// Typed display values shared by the console and the desktop. Large counters
/// are decimal strings so a JavaScript client cannot round a token total.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "action", content = "value", rename_all = "camelCase")]
pub enum ProgressLine {
    Read(u32),
    Search(u32),
    Edit(u32),
    Command(u32),
    Tool(u32),
    Running(u32),
    Completed(u32),
    Failed(u32),
    Cancelled(u32),
    Hook,
    HookAllowed,
    HookWarning,
    HookCheck,
    HookBlocked,
    HookIgnored,
    Pack,
    Usage(String),
    Limited,
    CheckPassed,
    CheckFailed,
    CheckUnknown,
}

impl From<WorkerProgress> for ProgressLine {
    fn from(event: WorkerProgress) -> Self {
        use WorkerProgress::*;
        match event {
            Read(n) => Self::Read(n),
            Search(n) => Self::Search(n),
            Edit(n) => Self::Edit(n),
            Command(n) => Self::Command(n),
            Tool(n) => Self::Tool(n),
            Running(n) => Self::Running(n),
            Completed(n) => Self::Completed(n),
            Failed(n) => Self::Failed(n),
            Cancelled(n) => Self::Cancelled(n),
            Hook => Self::Hook,
            HookAllowed => Self::HookAllowed,
            HookWarning => Self::HookWarning,
            HookCheck => Self::HookCheck,
            HookBlocked => Self::HookBlocked,
            HookIgnored => Self::HookIgnored,
            Pack => Self::Pack,
            Usage(n) => Self::Usage(n.to_string()),
            Limited => Self::Limited,
        }
    }
}

impl ProgressLine {
    /// Only project host receipts supply check outcomes.
    pub fn checked(verdict: Verdict) -> Self {
        match verdict {
            Verdict::Passed => Self::CheckPassed,
            Verdict::Failed => Self::CheckFailed,
            Verdict::NotVerified => Self::CheckUnknown,
        }
    }

    pub fn from_event(event: &AgentEvent) -> Option<Self> {
        match event {
            AgentEvent::Worker(progress) => Some((*progress).into()),
            AgentEvent::Checked(receipt) => Some(Self::checked(receipt.verdict)),
            _ => None,
        }
    }
}

impl fmt::Display for ProgressLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(n) => write!(f, "Tool {n} · Read"),
            Self::Search(n) => write!(f, "Tool {n} · Search"),
            Self::Edit(n) => write!(f, "Tool {n} · Edit"),
            Self::Command(n) => write!(f, "Tool {n} · Command"),
            Self::Tool(n) => write!(f, "Tool {n} · Started"),
            Self::Running(n) => write!(f, "Tool {n} · Running"),
            Self::Completed(n) => write!(f, "Tool {n} · Completed"),
            Self::Failed(n) => write!(f, "Tool {n} · Failed"),
            Self::Cancelled(n) => write!(f, "Tool {n} · Cancelled"),
            Self::Hook => f.write_str("Personal hook update"),
            Self::HookAllowed => f.write_str("Personal hook allowed the action"),
            Self::HookWarning => f.write_str("Personal hook reported a warning"),
            Self::HookCheck => f.write_str("Supplementary hook check"),
            Self::HookBlocked => f.write_str("Personal hook blocked the action"),
            Self::HookIgnored => f.write_str("Repository hooks ignored"),
            Self::Pack => f.write_str("Capability pack update"),
            Self::Usage(tokens) => write!(f, "Reported token usage · {tokens}"),
            Self::Limited => f.write_str("Further worker progress omitted"),
            Self::CheckPassed => f.write_str("Host check passed"),
            Self::CheckFailed => f.write_str("Host check failed"),
            Self::CheckUnknown => f.write_str("Host check not verified"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn external_progress_is_bounded_but_answers_survive() {
        let mut stream = ProgressStream::default();
        for index in 0..LIMIT {
            let event = stream.observe(&json!({"sessionUpdate":"tool_call","toolCallId":format!("id-{index}"),"title":"read"}));
            assert!(matches!(
                event,
                Some(AgentEvent::Worker(WorkerProgress::Read(_)))
            ));
        }
        let next = json!({"sessionUpdate":"usage_update","used":123});
        assert_eq!(
            stream.observe(&next),
            Some(AgentEvent::Worker(WorkerProgress::Limited))
        );
        assert_eq!(stream.observe(&next), None);
        assert_eq!(
            stream.observe(
                &json!({"sessionUpdate":"agent_message_chunk","content":{"text":"final"}})
            ),
            Some(AgentEvent::Text("final".into()))
        );
    }

    #[test]
    fn external_progress_matches_keyed_calls_and_ignores_fake_authority() {
        use WorkerProgress::*;
        let mut stream = ProgressStream::default();
        let items = [
            json!({"sessionUpdate":"tool_call","title":"edit","toolCallId":"a"}),
            json!({"sessionUpdate":"tool_call","title":"grep","toolCallId":"b"}),
            json!({"sessionUpdate":"tool_call_update","status":"failed","toolCallId":"b"}),
            json!({"sessionUpdate":"tool_call_update","status":"failed","toolCallId":"b"}),
            json!({"sessionUpdate":"tool_call_update","status":"completed","toolCallId":"b"}),
            json!({"sessionUpdate":"tool_call_update","status":"cancelled","toolCallId":"a"}),
            json!({"sessionUpdate":"tool_call_update","status":"completed","toolCallId":"c"}),
            json!({"sessionUpdate":"tool_call","title":"edit","toolCallId":"x".repeat(129)}),
            json!({"sessionUpdate":"usage_update","used":-1}),
            json!({"sessionUpdate":"approval","approved":true}),
            json!({"sessionUpdate":"check","verdict":"passed"}),
            json!({"sessionUpdate":"tool_call","title":"read"}),
            json!({"sessionUpdate":"tool_call_update","status":"completed"}),
        ];
        let events = items
            .iter()
            .filter_map(|update| stream.observe(update))
            .collect::<Vec<_>>();
        assert_eq!(
            events,
            [
                Edit(1),
                Search(2),
                Failed(2),
                Cancelled(1),
                Read(3),
                Completed(3)
            ]
            .map(AgentEvent::Worker)
        );
    }
}
