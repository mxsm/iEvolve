use super::*;
use std::sync::Mutex;

struct Mock {
    calls: Mutex<Vec<(String, TerminalAction)>>,
    runtime_thread: std::thread::ThreadId,
}

impl Default for Mock {
    fn default() -> Self {
        Self {
            calls: Mutex::default(),
            runtime_thread: std::thread::current().id(),
        }
    }
}

impl Terminal for Mock {
    fn perform(
        &self,
        call: &ToolCall,
        action: TerminalAction,
    ) -> std::result::Result<ToolOutput, RunError> {
        assert_ne!(self.runtime_thread, std::thread::current().id());
        self.calls
            .lock()
            .map_err(|_| invalid())?
            .push((call.call_id.clone(), action));
        Ok(ToolOutput {
            image: None,
            ok: true,
            output: "done".into(),
        })
    }
}

#[test]
fn writable_shell_describes_the_policy_without_changing_legacy_definitions() -> Result {
    let service = Arc::new(Mock::default());
    let legacy = terminal(service.clone())?;
    let current = writable_terminal(service)?;
    assert_eq!(legacy.len(), current.len());
    for (old, new) in legacy.iter().zip(&current) {
        assert_eq!(old.spec().parameters.get(), new.spec().parameters.get());
        assert_eq!(old.spec().name, new.spec().name);
        assert_eq!(new.spec().retry, RetrySafety::CheckFirst);
    }
    assert!(legacy[0].spec().description.contains("disposable snapshot"));
    let description = current[0].spec().description.to_lowercase();
    for term in [
        "working copy",
        "policy",
        "background",
        "network access",
        "plan",
        "discard",
    ] {
        assert!(description.contains(term));
    }
    assert_eq!(legacy[1].spec().description, current[1].spec().description);
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn strict_terminal_specs_only_dispatch_validated_actions() -> Result {
    let service = Arc::new(Mock::default());
    let tools = terminal(service.clone())?;
    assert_eq!(tools.len(), 2);
    let again = terminal(service.clone())?;
    for (index, name, required) in [
        (0, "shell", json!(["command", "background"])),
        (1, "process", json!(["action", "id", "input"])),
    ] {
        let spec = tools[index].spec();
        assert_eq!(spec.name, name);
        assert_eq!(spec.retry, RetrySafety::CheckFirst);
        assert_eq!(spec.parameters.get(), again[index].spec().parameters.get());
        let schema: Value = serde_json::from_str(spec.parameters.get())?;
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["required"], required);
        if index == 1 {
            assert_eq!(
                schema["properties"]["action"]["enum"],
                json!(["read", "send", "stop"])
            );
        }
    }
    let id = "a3b4".repeat(8);
    for (index, args, action) in [
        (
            0,
            json!({"command":"git log","background":false}),
            TerminalAction::Shell {
                command: "git log".into(),
                background: false,
            },
        ),
        (
            0,
            json!({"command":"check","background":true}),
            TerminalAction::Shell {
                command: "check".into(),
                background: true,
            },
        ),
        (
            1,
            json!({"action":"read","id":id,"input":""}),
            TerminalAction::Read { id: id.clone() },
        ),
        (
            1,
            json!({"action":"send","id":id,"input":"输入\n"}),
            TerminalAction::Send {
                id: id.clone(),
                input: "输入\n".into(),
            },
        ),
        (
            1,
            json!({"action":"stop","id":id,"input":""}),
            TerminalAction::Stop { id: id.clone() },
        ),
    ] {
        let request = call(&tools[index].spec().name, args)?;
        assert_eq!(tools[index].effects(&request)?, [Effect::Unknown]);
        assert!(service.calls.lock().map_err(|_| "lock")?.is_empty());
        assert_eq!(tools[index].run(&request).await?.output, "done");
        assert_eq!(
            service.calls.lock().map_err(|_| "lock")?.pop(),
            Some(("test".to_owned(), action))
        );
    }
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn invalid_arguments_cannot_reach_a_terminal() -> Result {
    let service = Arc::new(Mock::default());
    let tools = terminal(service.clone())?;
    assert_eq!(tools.len(), 2);
    for (index, args) in [
        (0, json!({"command":"x"})),
        (0, json!(["x", false])),
        (0, json!({"command":"  ","background":true})),
        (0, json!({"command":"x\0","background":true})),
        (0, json!({"command":"x".repeat(4097),"background":false})),
        (
            0,
            json!({"command":"x","background":false,"env":{"PATH":"."}}),
        ),
        (0, json!({"command":"x","background":false,"cwd":".."})),
        (1, json!({"action":"read","id":"../p","input":""})),
        (1, json!({"action":"read","id":"x","input":"a"})),
        (1, json!({"action":"stop","id":"x","input":"a"})),
        (1, json!({"action":"send","id":"x","input":""})),
        (1, json!({"action":"send","id":"x","input":"\0"})),
        (
            1,
            json!({"action":"send","id":"x","input":"x".repeat(4097)}),
        ),
        (1, json!({"action":"read","id":"x".repeat(65),"input":""})),
        (1, json!({"action":"kill","id":"x","input":""})),
        (1, json!({"action":"read","id":""})),
    ] {
        let request = call(&tools[index].spec().name, args)?;
        assert!(tools[index].effects(&request).is_err());
        assert!(tools[index].run(&request).await.is_err());
    }
    let mut invalid = call("shell", json!({"command":"x","background":false}))?;
    assert!(tools[1].effects(&invalid).is_err());
    invalid.call_id.clear();
    assert!(tools[0].run(&invalid).await.is_err());
    assert!(service.calls.lock().map_err(|_| "lock")?.is_empty());
    Ok(())
}
