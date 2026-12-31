use super::*;
type Test = io::Result<()>;

#[derive(Default)]
struct Owner {
    finish: Option<String>,
    approvals: Vec<Value>,
    requests: usize,
    refuse: bool,
    cancel: bool,
}

impl Controller for Owner {
    fn progress(&mut self, _: &Value) {}
    fn approve(&mut self, detail: &Value) -> bool {
        self.approvals.push(detail.clone());
        !self.refuse
    }
    fn cancelled(&self) -> bool {
        self.cancel
    }
    fn model(&mut self, _: &[u8]) -> (u16, Vec<u8>) {
        self.requests += 1;
        let finish = self.finish.as_deref().unwrap_or("stop");
        let event = json!({"choices":[{"finish_reason":finish}]});
        (
            200,
            format!("data: {event}\n\ndata: [DONE]\n\n").into_bytes(),
        )
    }
}

const REQUEST: &[u8] =
    br#"{"model":"qwen3:1.7b","stream":true,"messages":[{"role":"user","content":"Fix"}]}"#;

fn dialog(id: &str, title: &str, detail: &Value) -> Value {
    json!({"type":"extension_ui_request","method":"confirm","id":id,"title":title,"message":detail.to_string()})
}
fn ready() -> Value {
    dialog(
        "init",
        "ievolve.ready",
        &json!({"version":1,"tools":["read","edit"]}),
    )
}
fn state() -> Value {
    json!({"type":"response","id":"state","command":"get_state","success":true,"data":{
        "model":{"id":MODEL,"provider":"ievolve","api":"openai-completions","baseUrl":"http://127.0.0.1:8080/v1"},
        "sessionId":"isolated","isCompacting":false,"isStreaming":false,"autoCompactionEnabled":false,"messageCount":0,"pendingMessageCount":0
    }})
}

fn start(session: &mut Session<'_>, owner: &mut Owner) -> Test {
    let replies = session.receive(ready(), owner)?;
    assert_eq!(
        replies[0],
        json!({"type":"extension_ui_response","id":"init","confirmed":true})
    );
    assert_eq!(replies[1], json!({"type":"get_state","id":"state"}));
    let prompt = session.receive(state(), owner)?;
    assert_eq!(
        prompt[0],
        json!({"type":"prompt","id":"task","message":session.goal})
    );
    session.receive(json!({"type":"response","id":"task","command":"prompt","success":true,"data":{"disposition":"started"}}),owner)?;
    session.receive(json!({"type":"agent_start"}), owner)?;
    Ok(())
}

fn end() -> Value {
    json!({"type":"agent_end","willRetry":false,"messages":[{"role":"assistant","stopReason":"stop","model":MODEL,"provider":"ievolve"}]})
}

#[test]
fn a_local_response_and_final_settlement_are_both_required() -> Test {
    let mut owner = Owner::default();
    let mut s = Session {
        goal: "Fix",
        ..Default::default()
    };
    assert!(s.model(REQUEST, &mut owner).is_err());
    start(&mut s, &mut owner)?;
    assert!(s.receive(end(), &mut owner).is_err());
    assert!(
        s.model(br#"{"model":"remote","stream":true}"#, &mut owner)
            .is_err()
    );
    assert_eq!(owner.requests, 0);
    s.model(REQUEST, &mut owner)?;
    s.receive(end(), &mut owner)?;
    assert_eq!(s.phase, Phase::Ended);
    s.receive(json!({"type":"agent_settled","aborted":false}), &mut owner)?;
    assert_eq!(s.phase, Phase::Settled);
    assert!(s.receive(end(), &mut owner).is_err());
    assert!(s.model(REQUEST, &mut owner).is_err());
    assert_eq!(owner.requests, 1);
    Ok(())
}

#[test]
fn unexpected_configuration_cancellation_and_oversized_frames_fail_closed() -> Test {
    let mut owner = Owner::default();
    let mut other = state();
    other["data"]["model"]["provider"] = "external".into();
    let mut s = Session {
        goal: "Fix",
        ..Default::default()
    };
    s.receive(ready(), &mut owner)?;
    assert!(s.receive(other, &mut owner).is_err());
    let mut s = Session {
        goal: "Fix",
        ..Default::default()
    };
    start(&mut s, &mut owner)?;
    owner.cancel = true;
    assert!(s.model(REQUEST, &mut owner).is_err());
    assert_eq!(owner.requests, 0);
    owner.cancel = false;
    assert!(
        s.receive(
            json!({"type":"message_start","message":"x".repeat(1_048_577)}),
            &mut owner
        )
        .is_err()
    );
    Ok(())
}

fn begin(detail: &Value) -> Value {
    json!({"type":"tool_execution_start","toolName":detail["tool"],"toolCallId":detail["id"],"args":detail["args"]})
}
fn finish(detail: &Value) -> Value {
    json!({"type":"tool_execution_end","toolName":detail["tool"],"toolCallId":detail["id"],"isError":false})
}
#[test]
fn only_the_approved_literal_edit_can_leave_the_working_copy() -> Test {
    let files = vec![("code".into(), "one\r\n".into())];
    let mut s = Session {
        goal: "Fix",
        files: &files,
        ..Default::default()
    };
    let mut owner = Owner::default();
    start(&mut s, &mut owner)?;
    s.model(REQUEST, &mut owner)?;
    let read = json!({"id":"read-1","tool":"read","args":{"path":"code"}});
    let edit =
        json!({"id":"edit-1","tool":"edit","args":{"path":"code","oldText":"one","newText":"two"}});
    s.receive(begin(&read), &mut owner)?;
    assert!(
        s.receive(dialog("wrong", "ievolve.tool", &edit), &mut owner)
            .is_err()
    );
    assert!(owner.approvals.is_empty());
    let confirm = dialog("confirm-1", "ievolve.tool", &read);
    assert_eq!(
        s.receive(confirm.clone(), &mut owner)?[0]["confirmed"],
        true
    );
    assert!(s.receive(confirm, &mut owner).is_err());
    s.receive(finish(&read), &mut owner)?;
    s.model(REQUEST, &mut owner)?;
    s.receive(begin(&edit), &mut owner)?;
    assert_eq!(
        s.receive(dialog("confirm-2", "ievolve.tool", &edit), &mut owner)?[0]["confirmed"],
        true
    );
    assert_eq!(owner.approvals, [read, edit.clone()]);
    let exact = vec![("code".into(), "two\r\n".into())];
    assert!(s.authorized(&exact));
    s.receive(finish(&edit), &mut owner)?;
    assert!(s.authorized(&exact));
    assert!(!s.authorized(&[("code".into(), "two\n".into())]));
    assert!(!s.authorized(&[("other".into(), "two\r\n".into())]));
    assert!(s.receive(end(), &mut owner).is_err());
    assert!(s.receive(begin(&edit), &mut owner).is_err());
    Ok(())
}

#[test]
fn line_endings_of_an_edit_are_taken_literally() -> Test {
    let files = vec![("code".into(), "one\r\ntwo\r\n".into())];
    let edit = |old: &str, new: &str| json!({"id":"edit","tool":"edit","args":{"path":"code","oldText":old,"newText":new}});
    let read = json!({"id":"read","tool":"read","args":{"path":"code"}});
    // The extension writes this text itself, so the host expects the same bytes.
    for (change, after) in [
        (edit("one", "1\n2"), Some("1\n2\r\ntwo\r\n")),
        (edit("one\ntwo", "1"), None),
    ] {
        let mut s = Session {
            goal: "Fix",
            files: &files,
            ..Default::default()
        };
        let mut owner = Owner::default();
        start(&mut s, &mut owner)?;
        s.model(REQUEST, &mut owner)?;
        s.receive(begin(&read), &mut owner)?;
        s.receive(dialog("a", "ievolve.tool", &read), &mut owner)?;
        s.receive(finish(&read), &mut owner)?;
        s.model(REQUEST, &mut owner)?;
        let begun = s.receive(begin(&change), &mut owner);
        assert_eq!(begun.is_ok(), after.is_some());
        if let Some(after) = after {
            s.receive(dialog("b", "ievolve.tool", &change), &mut owner)?;
            assert!(s.authorized(&[("code".into(), after.into())]));
        }
    }
    Ok(())
}

#[test]
fn a_declined_call_cannot_start_more_work() -> Test {
    let files = vec![("code".into(), "one".into())];
    let mut s = Session {
        goal: "Fix",
        files: &files,
        ..Default::default()
    };
    let mut owner = Owner {
        refuse: true,
        ..Default::default()
    };
    start(&mut s, &mut owner)?;
    s.model(REQUEST, &mut owner)?;
    let read = json!({"id":"read","tool":"read","args":{"path":"code"}});
    s.receive(begin(&read), &mut owner)?;
    assert_eq!(
        s.receive(dialog("confirm", "ievolve.tool", &read), &mut owner)?[0]["confirmed"],
        false
    );
    assert_eq!(s.phase, Phase::Refused);
    assert!(s.model(REQUEST, &mut owner).is_err());
    assert!(s.receive(finish(&read), &mut owner).is_err());
    assert_eq!(owner.requests, 1);
    Ok(())
}

const CART: &str = "def total(a, b):\n    return a - b\n";
const CASE: &str = "from cart import total\nassert total(20, 10) == 30\n";

#[test]
fn replay_local_pi_cart_exchange() -> Result<(), Box<dyn std::error::Error>> {
    let _ = cart_changes()?;
    Ok(())
}

fn cart_changes() -> Result<(String, ievolve_core::Check), Box<dyn std::error::Error>> {
    use crate::agents::{ConsentStore, brief::Brief};
    use ievolve_store::memory::Audience;
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../../../tests/fixtures/pi/cart.json"
    ))?;
    assert_eq!(fixture["version"], crate::agents::pi::VERSION);
    let root = tempfile::tempdir()?;
    let project = root.path().join("cart");
    std::fs::create_dir(&project)?;
    std::fs::write(project.join("cart.py"), CART)?;
    std::fs::write(project.join("test_cart.py"), CASE)?;
    let mut access = crate::CloudAccess::system()?;
    access.credentials = crate::access::test_credentials();
    access.consent = std::sync::Arc::new(ConsentStore::new(root.path().join("state")));
    let check: ievolve_core::Check = serde_json::from_value(fixture["check"].clone())?;
    let brief = Brief::prepare(
        &access,
        &project,
        fixture["goal"].as_str().ok_or("missing task")?,
        std::slice::from_ref(&check),
        Audience::Local,
    )?;
    let files = vec![
        ("cart.py".into(), CART.into()),
        ("test_cart.py".into(), CASE.into()),
    ];
    let mut s = Session {
        goal: &brief.prompt,
        files: &files,
        ..Default::default()
    };
    let mut owner = Owner::default();
    let mut replies = std::collections::VecDeque::new();
    for item in fixture["exchange"].as_array().ok_or("missing events")? {
        if let Some(reply) = item.get("client") {
            assert_eq!(replies.pop_front().as_ref(), Some(reply));
            continue;
        }
        assert!(replies.is_empty());
        let event = item.get("server").ok_or("missing event")?;
        if event["type"] == "message_end" && event["message"]["role"] == "assistant" {
            // The private RPC trace contains assistant stop reasons, not raw HTTP frames.
            owner.finish = Some(
                event["message"]["rawStopReason"]
                    .as_str()
                    .ok_or("missing stop reason")?
                    .to_owned(),
            );
            s.model(REQUEST, &mut owner)?;
        }
        replies.extend(s.receive(event.clone(), &mut owner)?);
    }
    assert!(replies.is_empty());
    assert_eq!(s.phase, Phase::Settled);
    // The model requested both tools in the same turn.
    assert_eq!(owner.requests, 2);
    assert_eq!(owner.approvals.len(), 2);
    assert_eq!(owner.approvals[0]["tool"], "read");
    assert_eq!(owner.approvals[1]["tool"], "edit");
    assert!(s.authorized(&[(
        "cart.py".into(),
        "def total(a, b):\n    return a + b\n".into()
    )]));
    assert!(!s.authorized(&[("test_cart.py".into(), "pass".into())]));

    Ok((s.edits.remove("cart.py").ok_or("missing edit")?, check))
}

#[test]
#[ignore = "replay the approved Pi edit and run the frozen test in a local command runner"]
fn verify_local_pi_cart_before_and_after_the_edit() -> Result<(), Box<dyn std::error::Error>> {
    let (after, check) = cart_changes()?;
    assert_eq!(check.command, "python3 test_cart.py");
    for (code, expected) in [(CART, 1), (after.as_str(), 0)] {
        let files = vec![
            ("cart.py".into(), code.into()),
            ("test_cart.py".into(), CASE.into()),
        ];
        let (result, changes) = ievolve_commands::run_cancellable(
            files,
            &check.command,
            false,
            Duration::from_secs(15),
            &[],
            || false,
        )?;
        assert_eq!(result.status, Some(expected));
        assert!(changes.is_empty());
    }
    Ok(())
}
