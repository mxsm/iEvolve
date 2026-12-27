use super::*;
type Test = io::Result<()>;

#[derive(Default)]
struct Owner {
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
        (
            200,
            b"data: {\"choices\":[{\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_vec(),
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
fn only_the_approved_literal_edit_can_leave_the_sandbox() -> Test {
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
