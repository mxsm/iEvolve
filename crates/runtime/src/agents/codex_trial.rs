//! Replay the captured tool call with the pinned program. No keys or upstream.
#[cfg(feature = "live")]
use super::{Agent, Duration, Frame, io, thread};
use serde_json::Value;
#[cfg(feature = "live")]
use serde_json::json;

const RECORDING: &str = include_str!("../../../../tests/fixtures/acp/codex-app-server.json");
#[cfg(feature = "live")]
const FILE: &str = "# Delivery settings\n[client]\nretries = 2\ntimeout = 10\n";
type Test = Result<(), Box<dyn std::error::Error>>;

#[test]
fn recorded_app_server_edit_requires_a_single_approval_and_a_separate_cancel() -> Test {
    let recording: Value = serde_json::from_str(RECORDING)?;
    let messages = recording["edit"].as_array().ok_or("edit")?;
    let accepted = messages
        .iter()
        .position(|m| m["client"]["result"]["decision"] == "accept")
        .ok_or("approval")?;
    let request = &messages[accepted - 1]["server"];
    assert_eq!(request["method"], "item/fileChange/requestApproval");
    assert_eq!(request["id"], messages[accepted]["client"]["id"]);
    let edit = messages[accepted + 1..]
        .iter()
        .find(|m| m["server"]["params"]["item"]["type"] == "fileChange")
        .ok_or("file change")?;
    let item = &edit["server"]["params"]["item"];
    assert_eq!(item["id"], request["params"]["itemId"]);
    assert_eq!(item["status"], "completed");
    assert_eq!(item["changes"][0]["path"], "/workspace/client.ini");
    assert_eq!(
        messages.last().ok_or("end")?["server"]["params"]["turn"]["status"],
        "completed"
    );
    let cancel = recording["cancel"]
        .as_array()
        .ok_or("cancel")?
        .last()
        .ok_or("interrupt")?;
    assert_eq!(cancel["client"]["method"], "turn/interrupt");
    assert_ne!(
        cancel["client"]["params"]["threadId"],
        request["params"]["threadId"]
    );
    Ok(())
}

#[cfg(feature = "live")]
pub(super) fn response(patch: &Value, edit: bool) -> Vec<u8> {
    let mut wire = String::new();
    if edit {
        let item = json!({"type":"custom_tool_call","name":"apply_patch","input":patch,"call_id":"call_example","id":"ctc_example","status":"completed"});
        wire += &format!(
            "data: {}\n\n",
            json!({"type":"response.output_item.done","output_index":0,"item":item})
        );
    }
    wire += "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_example\",\"status\":\"completed\"}}\n\n";
    wire.into_bytes()
}

#[cfg(feature = "live")]
#[test]
#[ignore = "needs the pinned Linux program and local command runner"]
fn app_server_replays_the_signed_edit_and_interrupts_an_idle_turn() -> Test {
    let folder = std::env::var("IEVOLVE_TEST_CODEX")?;
    let recording: Value = serde_json::from_str(RECORDING)?;
    for cancel in [false, true] {
        let args = [
            "python3",
            "-I",
            "-S",
            "-B",
            "-c",
            include_str!("codex/start.py"),
            &folder,
        ]
        .map(String::from);
        let mut agent = Agent::open_responses(
            vec![("client.ini".into(), FILE.into())],
            &args,
            &Default::default(),
            std::slice::from_ref(&folder),
            Duration::from_secs(45),
        )?;
        let mut messages = recording[if cancel { "cancel" } else { "edit" }]
            .as_array()
            .ok_or("session")?
            .iter()
            .filter_map(|r| r.get("client"))
            .cloned();
        let send = |message: Value| agent.send(&serde_json::to_vec(&message)?);
        send(messages.next().ok_or("init")?)?;
        let mut thread_id = Value::Null;
        let mut turn_id = Value::Null;
        let mut calls = 0;
        let mut approved = false;
        let mut proposed = Value::Null;
        loop {
            let Some(frame) = agent.poll()? else {
                thread::sleep(Duration::from_millis(10));
                continue;
            };
            let next = || io::Error::other("missing request");
            match frame {
                Frame::Mcp(_) => return Err("unexpected MCP call".into()),
                Frame::Finished => return Err("premature exit".into()),
                Frame::Model(body) => {
                    let request: Value = serde_json::from_slice(&body)?;
                    assert_eq!(request["model"], "gpt-5.4-mini");
                    if cancel {
                        assert!(turn_id.is_string());
                        let mut stop = messages.next().ok_or_else(next)?;
                        stop["params"] = json!({"threadId":thread_id,"turnId":turn_id});
                        agent.send(&serde_json::to_vec(&stop)?)?;
                        break;
                    }
                    calls += 1;
                    assert!(calls <= 2);
                    agent.respond(200, &response(&recording["patch"], calls == 1))?;
                }
                Frame::Line(line) => {
                    let m: Value = serde_json::from_slice(&line)?;
                    let method = m["method"].as_str().unwrap_or("");
                    assert!(m["error"].is_null() && method != "error");
                    match (method, m["id"].as_u64()) {
                        ("", Some(1)) => {
                            for _ in 0..2 {
                                agent.send(&serde_json::to_vec(
                                    &messages.next().ok_or_else(next)?,
                                )?)?;
                            }
                        }
                        ("", Some(2)) => {
                            thread_id = m["result"]["thread"]["id"].clone();
                            let mut turn = messages.next().ok_or_else(next)?;
                            turn["params"]["threadId"] = thread_id.clone();
                            agent.send(&serde_json::to_vec(&turn)?)?;
                        }
                        ("", Some(3)) => turn_id = m["result"]["turn"]["id"].clone(),
                        ("item/started", _) if m["params"]["item"]["type"] == "fileChange" => {
                            let item = &m["params"]["item"];
                            assert_eq!(
                                item["changes"],
                                recording["edit"]
                                    .as_array()
                                    .ok_or_else(next)?
                                    .iter()
                                    .find(|m| m["server"]["params"]["item"]["type"] == "fileChange")
                                    .ok_or_else(next)?["server"]["params"]["item"]["changes"]
                            );
                            proposed = item["id"].clone();
                        }
                        ("item/fileChange/requestApproval", _)
                            if !approved && proposed.is_string() =>
                        {
                            assert_eq!(m["params"]["itemId"], proposed);
                            assert!(m["params"]["grantRoot"].is_null());
                            let mut answer = messages.next().ok_or_else(next)?;
                            answer["id"] = m["id"].clone();
                            agent.send(&serde_json::to_vec(&answer)?)?;
                            approved = true;
                        }
                        ("turn/completed", _) => {
                            assert_eq!(m["params"]["turn"]["status"], "completed");
                            break;
                        }
                        (_, Some(_)) => return Err("unexpected approval".into()),
                        _ => {}
                    }
                }
            }
        }
        let (status, changes) = agent.finish(true)?;
        assert!(!status.unsupported);
        assert_eq!(status.status, Some(137));
        if cancel {
            assert!(changes.is_empty());
        } else {
            assert!(approved);
            assert_eq!(
                changes,
                vec![("client.ini".into(), FILE.replace(" = 2", " = 5"))]
            );
        }
    }
    Ok(())
}
