use super::*;

fn session() -> Result<Client> {
    let (mut client, _) = Client::start("change")?;
    client.receive(
        json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}),
        |_| false,
    )?;
    client.receive(
        json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":"unit"}}),
        |_| false,
    )?;
    Ok(client)
}
#[test]
fn only_allow_once_can_be_selected_and_cancel_wins() -> Result<()> {
    let mut c = session()?;
    let permission = json!({"jsonrpc":"2.0","id":9,"method":"session/request_permission","params":{"sessionId":"unit","toolCall":{"title":"edit"},"options":[{"kind":"allow_always","optionId":"forever"},{"kind":"allow_once","optionId":"one"},{"kind":"reject_once","optionId":"no"}]}});
    let result = |step: Step| step.reply.unwrap_or_default()["result"]["outcome"].clone();
    assert_eq!(
        result(c.receive(permission.clone(), |_| true)?)["optionId"],
        "one"
    );
    assert_eq!(
        result(c.receive(permission.clone(), |_| false)?)["optionId"],
        "no"
    );
    assert_eq!(
        c.cancel().ok_or(Error::Protocol)?["method"],
        "session/cancel"
    );
    assert_eq!(
        result(c.receive(permission, |_| panic!("cancelled"))?)["outcome"],
        "cancelled"
    );
    Ok(())
}
#[test]
fn unknown_methods_and_cross_session_permissions_cannot_grant_access() -> Result<()> {
    let mut c = session()?;
    let req =
        json!({"jsonrpc":"2.0","id":10,"method":"fs/write_text_file","params":{"path":"host"}});
    let reply = c
        .receive(req.clone(), |_| panic!("unsupported"))?
        .reply
        .ok_or(Error::Protocol)?;
    assert_eq!(reply["error"]["code"], -32601);
    assert!(c.trace().iter().any(|e| e["message"] == req));
    assert!(c.receive(json!({"jsonrpc":"2.0","method":"session/request_permission","id":10,"params":{"sessionId":"other"}}),|_|panic!("wrong session")).is_err());
    Ok(())
}
#[test]
fn recorded_dsh_protocol_drives_a_turn_and_preserves_every_update() -> Result<()> {
    let recording: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/acp/dsh.json"))
            .map_err(|_| Error::Protocol)?;
    let trace = recording["messages"].as_array().ok_or(Error::Protocol)?;
    let goal = trace[4]["message"]["params"]["prompt"][0]["text"]
        .as_str()
        .ok_or(Error::Protocol)?;
    let (mut client, init) = Client::start(goal)?;
    assert_eq!(init["params"]["clientCapabilities"], json!({}));
    let mut stop = None;
    for (i, m) in trace.iter().enumerate().take(15) {
        if m["from"] == "client" {
            continue;
        }
        let step = client.receive(m["message"].clone(), |_| false)?;
        if let Some(reply) = step.reply {
            assert_eq!(reply, trace[i + 1]["message"]);
        }
        stop = step.stop;
    }
    assert_eq!(stop.as_deref(), Some("end_turn"));
    assert_eq!(client.trace().len(), 15);
    assert!(
        client
            .trace()
            .iter()
            .any(|m| m["message"]["params"]["update"]["used"] == 1568)
    );
    Ok(())
}
