//! Count completed calls in one external task. Never infer a failure from
//! agent prose, a model transcript or an unsuccessful turn.
use crate::pack::limits::Limits;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Retry {
    // Some holds a pending command digest. Keep spent and ambiguous IDs as
    // None so replaying the start and result cannot create a new attempt.
    calls: BTreeMap<String, Option<String>>,
    limits: Limits,
    observed: bool,
}

fn name(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control))
}

fn identifier(value: &Value) -> Option<&str> {
    name(value).filter(|s| s.len() <= 256)
}

fn command(tool: &str, args: &Value) -> String {
    let mut args = args.clone();
    args.sort_all_objects();
    hex::encode(Sha256::digest(format!("{tool} {args}")))
}

fn dsh_call(update: &Value) -> Option<String> {
    let tool = update["title"].as_str()?;
    let args = &update["rawInput"];
    let fields = args.as_object()?;
    name(&args["file_path"])?;
    if update["status"] != "in_progress" || update["kind"] != "other" {
        return None;
    }
    let valid = match tool {
        "read" => fields.iter().all(|(key, value)| match key.as_str() {
            "file_path" => true,
            "limit" | "offset" => value.as_u64().is_some_and(|n| n > 0),
            _ => false,
        }),
        "edit" => {
            args["old_string"].is_string()
                && args["new_string"].is_string()
                && fields.iter().all(|(key, value)| match key.as_str() {
                    "file_path" | "old_string" | "new_string" => true,
                    "replace_all" => value.is_boolean(),
                    _ => false,
                })
        }
        _ => false,
    };
    valid.then(|| command(tool, args))
}

/// DSH returns one ACP text block. Comparing a partial block or ignoring
/// another result field could merge different diagnostics.
fn dsh_result(update: &Value) -> Option<&str> {
    let [block] = update["content"].as_array()?.as_slice() else {
        return None;
    };
    let content = &block["content"];
    let text = content["text"].as_str()?;
    (update.as_object()?.len() == 4
        && block.as_object()?.len() == 2
        && block["type"] == "content"
        && content.as_object()?.len() == 2
        && content["type"] == "text"
        && !text.trim().is_empty())
    .then_some(text)
}

impl Retry {
    pub(super) fn observable(&self) -> bool {
        self.observed
    }

    /// Only DSH reports a call ID, its exact arguments and a linked outcome
    /// over ACP. Pi stops on tool errors and has no result to compare here.
    pub(super) fn progress(&mut self, update: &Value, max: u32) -> bool {
        let Some(id) = identifier(&update["toolCallId"]) else {
            return false;
        };
        match update["sessionUpdate"].as_str() {
            Some("tool_call") => {
                self.calls
                    .entry(id.to_owned())
                    .and_modify(|pending| *pending = None)
                    .or_insert_with(|| dsh_call(update));
                false
            }
            Some("tool_call_update") => {
                let Some(call) = self.calls.insert(id.to_owned(), None).flatten() else {
                    return false;
                };
                let Some(text) = dsh_result(update) else {
                    return false;
                };
                match update["status"].as_str() {
                    Some("failed") => self.finish(&call, Some(text), max),
                    Some("completed") => self.finish(&call, None, max),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// The host handles Codex read_original itself. A failed lookup has
    /// exactly one diagnostic, independent of the contents of staged files.
    pub(super) fn original(&mut self, id: &Value, args: &Value, found: bool, max: u32) -> bool {
        let Some(id) = identifier(id) else {
            return false;
        };
        if self.calls.insert(id.to_owned(), None).is_some()
            || name(&args["path"]).is_none()
            || !args.as_object().is_some_and(|fields| {
                fields.iter().all(|(key, value)| match key.as_str() {
                    "path" => true,
                    "first_line" => value.as_u64().is_some_and(|n| n > 0),
                    _ => false,
                })
            })
        {
            return false;
        }
        let error = (!found).then_some("No such staged file or line range");
        self.finish(&command("read_original", args), error, max)
    }

    fn finish(&mut self, command: &str, error: Option<&str>, max: u32) -> bool {
        self.observed = true;
        if let Some(error) = error {
            // Preserve opaque text even if it resembles a native terminal
            // result, which Limits normally normalizes by exit and output.
            self.limits
                .failure(command, &format!("external {error}"), max)
        } else {
            self.limits.success(command);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Retry;
    use serde_json::{Value, json};

    fn read(id: &str, path: &str) -> Value {
        json!({"sessionUpdate":"tool_call", "toolCallId":id, "title":"read",
            "status":"in_progress", "kind":"other", "rawInput":{"file_path":path}})
    }

    fn result(id: &str, status: &str, text: &str) -> Value {
        json!({"sessionUpdate":"tool_call_update", "toolCallId":id, "status":status,
            "content":[{"type":"content", "content":{"type":"text","text":text}}]})
    }

    #[test]
    fn unlinked_results_and_agent_text_never_stop_the_turn() {
        let mut retry = Retry::default();
        let failed = result("one", "failed", "missing");
        for update in [
            failed.clone(),
            json!({"sessionUpdate":"agent_message_chunk", "content":{"text":failed.to_string()}}),
            json!({"sessionUpdate":"tool_call","title":"read"}),
            json!({"sessionUpdate":"tool_call_update","status":"failed"}),
            read("two", "a"),
            failed,
            result("two", "pending", "missing"),
        ] {
            assert!(!retry.progress(&update, 0));
        }
        assert!(!retry.observable());
    }

    #[test]
    fn incomplete_or_ambiguous_calls_and_diagnostics_are_unobservable() {
        for args in [
            json!({}),
            json!({"file_path":1}),
            json!({"file_path":"a\0b"}),
            json!({"file_path":"a","offset":"bad"}),
        ] {
            let mut retry = Retry::default();
            let mut call = read("bad", "a");
            call["rawInput"] = args;
            assert!(!retry.progress(&call, 0));
            assert!(!retry.progress(&result("bad", "failed", "missing"), 0));
            assert!(!retry.observable());
        }
        for content in [
            Value::Null,
            json!([]),
            json!([{"text":"missing"}]),
            json!([{"type":"content","content":{"type":"text","text":" "}}]),
            json!([{"type":"content","content":{"type":"text","text":"missing"}}, {}]),
        ] {
            let mut retry = Retry::default();
            let mut failure = result("id", "failed", "missing");
            failure["content"] = content;
            assert!(!retry.progress(&read("id", "a"), 0));
            assert!(!retry.progress(&failure, 0));
            assert!(!retry.progress(&result("id", "failed", "missing"), 0));
            assert!(!retry.observable());
        }
        let mut retry = Retry::default();
        assert!(!retry.progress(&read("duplicate", "a"), 0));
        assert!(!retry.progress(&read("duplicate", "b"), 0));
        assert!(!retry.progress(&result("duplicate", "failed", "missing"), 0));
        assert!(!retry.observable());
    }

    #[test]
    fn interleaved_calls_preserve_the_complete_error_text() {
        let mut retry = Retry::default();
        let first = r#"{"exit":1,"output":"missing","detail":"a"}"#;
        let second = r#"{"exit":1,"output":"missing","detail":"b"}"#;
        assert!(!retry.progress(&read("a", "file"), 1));
        assert!(!retry.progress(&read("b", "other"), 1));
        assert!(!retry.progress(&result("b", "failed", first), 1));
        assert!(!retry.progress(&result("a", "failed", first), 1));
        assert!(!retry.progress(&read("c", "file"), 1));
        assert!(!retry.progress(&result("c", "failed", second), 1));
        assert!(!retry.progress(&read("d", "file"), 1));
        assert!(retry.progress(&result("d", "failed", first), 1));
    }

    #[test]
    fn only_the_first_complete_failure_stops_a_zero_retry_task() {
        let mut retry = Retry::default();
        assert!(!retry.progress(&read("a", "file"), 0));
        assert!(!retry.progress(&result("a", "completed", "error"), 0));
        assert!(retry.observable());
        assert!(!retry.progress(&read("b", "file"), 0));
        assert!(retry.progress(&result("b", "failed", "error"), 0));
        assert!(!retry.progress(&result("b", "failed", "error"), 0));
    }

    #[test]
    fn count_distinct_attempts_of_the_same_call_and_error_only() {
        let mut retry = Retry::default();
        for (id, path, error) in [
            ("first", "a", "missing"),
            ("first", "a", "missing"),
            ("other", "b", "missing"),
            ("changed", "a", "denied"),
        ] {
            assert!(!retry.progress(&read(id, path), 1));
            assert!(!retry.progress(&result(id, "failed", error), 1));
        }
        assert!(retry.observable());
        assert!(!retry.progress(&read("again", "a"), 1));
        assert!(retry.progress(&result("again", "failed", "missing"), 1));
    }

    #[test]
    fn success_clears_failures_only_for_the_exact_edit() {
        let mut retry = Retry::default();
        let edit = |id: &str, new: &str| {
            json!({"sessionUpdate":"tool_call","toolCallId":id,"title":"edit",
                "status":"in_progress","kind":"other",
                "rawInput":{"file_path":"a","old_string":"x","new_string":new}})
        };
        for (id, new, status) in [
            ("a", "1", "failed"),
            ("b", "2", "failed"),
            ("c", "1", "completed"),
            ("d", "1", "failed"),
        ] {
            assert!(!retry.progress(&edit(id, new), 1));
            assert!(!retry.progress(&result(id, status, "conflict"), 1));
        }
        assert!(!retry.progress(&edit("e", "2"), 1));
        assert!(retry.progress(&result("e", "failed", "conflict"), 1));
    }

    #[test]
    fn original_reads_require_a_valid_call_id_and_exact_line_range() {
        let mut retry = Retry::default();
        let args = json!({"path":"a","first_line":1});
        assert!(!retry.original(&Value::Null, &args, false, 0));
        assert!(!retry.original(&json!(""), &args, false, 0));
        assert!(!retry.original(&json!("bad"), &json!({"path":"a","first_line":0}), false, 0));
        assert!(!retry.observable());
        assert!(!retry.original(&json!("one"), &args, false, 1));
        assert!(!retry.original(&json!("one"), &args, false, 1));
        assert!(!retry.original(&json!("two"), &json!({"path":"a","first_line":2}), false, 1));
        assert!(retry.observable());
        assert!(retry.original(&json!("three"), &args, false, 1));
    }
}
