use ievolve_core::*;

#[test]
fn legacy_check_bytes_and_explicit_shells_round_trip() -> Result<(), serde_json::Error> {
    let legacy = r#"{"requirement":"tests","command":"exit 0"}"#;
    let mut check: Check = serde_json::from_str(legacy)?;
    assert_eq!(check.shell, CheckShell::PosixSh);
    assert_eq!(serde_json::to_string(&check)?, legacy);
    for shell in [CheckShell::PosixSh, CheckShell::PowerShell] {
        check.shell = shell;
        let mut explicit = serde_json::to_value(&check)?;
        explicit["shell"] = shell.name().into();
        assert_eq!(serde_json::from_value::<Check>(explicit)?, check);
        let saved = serde_json::to_string(&check)?;
        assert_eq!(saved == legacy, shell == CheckShell::PosixSh);
        assert_eq!(serde_json::from_str::<Check>(&saved)?, check);
    }
    Ok(())
}

#[test]
fn verification_events_preserve_requirements_evidence_and_status() -> Result<(), serde_json::Error>
{
    let check = Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "Tests pass".into(),
        command: "cargo test".into(),
    };
    for (verdict, label) in [
        (Verdict::Passed, "passed"),
        (Verdict::Failed, "failed"),
        (Verdict::NotVerified, "not_verified"),
    ] {
        let result = CheckResult {
            evidence: None,
            check: check.clone(),
            started_ms: 1_760_000_000_000,
            duration_ms: 89,
            verdict,
            output: "line one\nline two".into(),
        };
        assert_eq!(serde_json::to_value(&result)?["verdict"], label);
        for event in [
            AgentEvent::Acceptance(vec![check.clone()]),
            AgentEvent::Checked(result.clone()),
            AgentEvent::Summary {
                changed: vec!["src/lib.rs".into()],
                checks: vec![result],
                verdict,
            },
        ] {
            let encoded = serde_json::to_vec(&event)?;
            assert_eq!(event, serde_json::from_slice(&encoded)?);
        }
    }
    Ok(())
}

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
