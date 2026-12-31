use super::*;
use crate::agents::{Attempt, Controller};
use serde_json::{Value, json};

type Test = Result<(), Box<dyn std::error::Error>>;

#[test]
fn pi_never_imports_a_repository_profile() {
    let source = ("src/model.rs".to_owned(), String::new());
    for path in [
        ".pi/settings.json",
        "sub/.PI/extensions/sample.js",
        "dir\\.pi\\auth.json",
        ".agents/skills/README.md",
        ".env",
        ".ievolve/hooks.json",
        ".git/config",
    ] {
        let files = [(path.to_owned(), "private".to_owned()), source.clone()];
        assert_eq!(visible(&files), std::slice::from_ref(&source), "{path}");
        assert!(launch(files.into(), "/tmp", Duration::from_secs(1)).is_err());
    }
}

#[test]
#[ignore = "requires the local command runner"]
fn pi_rejects_an_unpinned_program_without_executing_it() -> Test {
    let run = launch(vec![], "/tmp", Duration::from_secs(10))?;
    let mut owner = super::super::tests::Observer::default();
    let attempt = drive(run, "never start", &[], &mut owner)?;
    assert_eq!(attempt.status.status, Some(78));
    assert_ne!(attempt.stop, "end_turn");
    assert!(attempt.changes.is_empty() && attempt.trace.is_empty());
    Ok(())
}

#[derive(Default)]
pub(in crate::agents) struct Owner {
    pub approvals: Vec<Value>,
    pub requests: usize,
    pub refuse: bool,
    pub cancel: bool,
    stopped: bool,
}

impl Controller for Owner {
    fn progress(&mut self, event: &Value) {
        if self.cancel
            && event["sessionUpdate"] == "tool_call_update"
            && event["title"] == "edit"
            && event["status"] == "completed"
        {
            self.stopped = true;
        }
    }
    fn approve(&mut self, detail: &Value) -> bool {
        self.approvals.push(detail.clone());
        !self.refuse || detail["tool"] != "edit"
    }
    fn cancelled(&self) -> bool {
        self.stopped
    }
    fn model(&mut self, body: &[u8]) -> (u16, Vec<u8>) {
        let Ok(request) = serde_json::from_slice::<Value>(body) else {
            return (403, vec![]);
        };
        assert_eq!(request["model"], "qwen3:1.7b");
        self.requests += 1;
        let event =
            json!({"choices":[{"index":0,"delta":{"content":"Done"},"finish_reason":"stop"}]});
        (
            200,
            format!("data: {event}\n\ndata: [DONE]\n\n").into_bytes(),
        )
    }
}

pub(in crate::agents) fn simulate(
    mode: &str,
    files: &[(String, String)],
    owner: &mut Owner,
) -> io::Result<Attempt> {
    let program = include_str!("fake.py");
    let peer = Agent::open_proxied(
        files.to_vec(),
        &["python3", "-I", "-c", program, mode].map(String::from),
        &BTreeMap::new(),
        &[],
        Duration::from_secs(20),
    )?;
    drive(peer, "correct code", files, owner)
}

#[test]
#[ignore = "requires the local command runner"]
fn pi_refusal_cancel_crash_and_unapproved_changes_fail_closed() -> Test {
    let files = vec![("code".into(), "one\n".into())];
    for (mode, reason, retained) in [
        ("accept", "end_turn", true),
        ("refusal", "refused", false),
        ("cancel", "cancelled", true),
        ("crash", "interrupted", true),
        ("tamper", "interrupted", false),
    ] {
        let mut owner = Owner {
            refuse: mode == "refusal",
            cancel: mode == "cancel",
            ..Owner::default()
        };
        let result = simulate(mode, &files, &mut owner)?;
        assert_eq!(result.stop, reason, "{mode} {:?}", result.trace.last());
        assert_eq!(owner.approvals.len(), 2, "{mode}");
        assert_eq!(owner.approvals[0]["tool"], "read");
        assert_eq!(owner.approvals[1]["tool"], "edit");
        assert_eq!(owner.approvals[1]["args"]["path"], "code");
        assert_eq!(
            owner.requests,
            if matches!(mode, "accept" | "tamper") {
                2
            } else {
                1
            }
        );
        if retained {
            assert_eq!(result.changes, [("code".into(), "two\n".into())]);
        } else {
            assert!(result.changes.is_empty());
        }
        if mode == "cancel" {
            assert_eq!(result.status.status, Some(137));
        }
    }
    Ok(())
}
#[cfg(feature = "live")]
#[test]
#[ignore = "requires the pinned Pi installation and the local command runner"]
fn pi_binary_obeys_each_veto_and_cancellation_with_offline_responses() -> Test {
    struct Model {
        calls: usize,
        approvals: Vec<String>,
        mode: &'static str,
    }
    impl Controller for Model {
        fn progress(&mut self, _: &Value) {}
        fn approve(&mut self, detail: &Value) -> bool {
            let tool = detail["tool"].as_str().unwrap_or_default();
            assert_eq!(detail["args"]["path"], "sample.txt");
            self.approvals.push(tool.to_owned());
            self.mode != tool
        }
        fn cancelled(&self) -> bool {
            self.mode == "cancel" && self.calls > 0
        }
        fn model(&mut self, body: &[u8]) -> (u16, Vec<u8>) {
            let Ok(req) = serde_json::from_slice::<Value>(body) else {
                return (403, vec![]);
            };
            assert_eq!(req["model"], crate::LOCAL_MODEL);
            assert_eq!(req["stream"], true);
            assert!(!req.to_string().contains("project-only-text"));
            assert_eq!(req["tools"].as_array().map(Vec::len), Some(2));
            let mut delta = json!({"role":"assistant"});
            let finish = if self.calls < 2 {
                let (name, args) = if self.calls == 0 {
                    ("read", json!({"path":"sample.txt"}))
                } else {
                    (
                        "edit",
                        json!({"path":"sample.txt","oldText":"one","newText":"two"}),
                    )
                };
                delta["tool_calls"] = json!([{"index":0,"id":format!("call_{}",self.calls),"type":"function","function":{"name":name,"arguments":args.to_string()}}]);
                "tool_calls"
            } else {
                delta["content"] = "Done".into();
                "stop"
            };
            self.calls += 1;
            let make = |d: Value, f: Value| json!({"id":"mock","object":"chat.completion.chunk","created":1,"model":crate::LOCAL_MODEL,"choices":[{"index":0,"delta":d,"finish_reason":f}]});
            (
                200,
                format!(
                    "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                    make(delta, Value::Null),
                    make(json!({}), json!(finish))
                )
                .into_bytes(),
            )
        }
    }
    let folder = std::env::var("IEVOLVE_TEST_PI")?;
    let files = vec![
        ("sample.txt".into(), "one\n".into()),
        ("AGENTS.md".into(), "project-only-text".into()),
    ];
    for (mode, expected, calls) in [
        ("ok", "end_turn", 3),
        ("read", "refused", 1),
        ("edit", "refused", 2),
        ("cancel", "cancelled", 1),
    ] {
        let mut model = Model {
            mode,
            calls: 0,
            approvals: vec![],
        };
        let run = launch(files.clone(), &folder, Duration::from_secs(30))?;
        let attempt = drive(run, "correct sample.txt", &files, &mut model)?;
        assert_eq!(
            attempt.stop,
            expected,
            "{mode}: status={:?}, last={:?}",
            attempt.status.status,
            attempt.trace.last()
        );
        assert_eq!(model.calls, calls);
        if mode == "ok" {
            assert_eq!(attempt.status.status, Some(0));
            assert_eq!(model.approvals, ["read", "edit"]);
            assert_eq!(attempt.changes, [("sample.txt".into(), "two\n".into())]);
        } else {
            assert!(attempt.changes.is_empty());
            assert_eq!(attempt.status.status, Some(137));
        }
    }
    Ok(())
}
