use ievolve_core::*;

#[test]
fn keeps_provider_bytes_and_decodes_only_the_discriminator()
-> Result<(), Box<dyn std::error::Error>> {
    let bytes = r#"{ "arguments":"{}", "type":"function_call", "name":"read", "call_id":"c", "extra":1.00, "escaped":"\u0041" }"#;
    let item: Item = serde_json::from_str(bytes)?;
    assert_eq!(
        item.kind()?,
        ItemKind::ToolCall {
            call_id: "c".into(),
            name: "read".into(),
            arguments: "{}".into()
        }
    );
    let event = ModelEvent::Item(item);
    let encoded = serde_json::to_string(&event)?;
    let decoded: ModelEvent = serde_json::from_str(&encoded)?;
    assert_eq!(event, decoded);
    assert!(encoded.contains(bytes));
    let malformed: Item = serde_json::from_str(r#"{"type":"function_call"}"#)?;
    assert_eq!(malformed.kind(), Err(ModelError::InvalidItem));
    let unknown: Item = serde_json::from_str(r#"{"type":"future","arguments":[1,2]}"#)?;
    assert_eq!(unknown.kind()?, ItemKind::Other);
    Ok(())
}

#[test]
fn executor_interfaces_are_object_safe() -> Result<(), serde_json::Error> {
    let _: Option<&dyn ModelProvider> = None;
    let _: Option<&dyn Tool> = None;
    let _: Option<&dyn Executor> = None;
    let _: Option<&dyn RunHandle> = None;
    let event = AgentEvent::ApprovalRequested {
        request: "a".into(),
        effects: vec![Effect::Write("src/lib.rs".into())],
    };
    assert_eq!(event, serde_json::from_slice(&serde_json::to_vec(&event)?)?);
    Ok(())
}
