use super::*;

mod rolling;
use ievolve_core::{BoxFut, ToolOutput, ToolSpec};
use serde_json::json;

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

// Declare arbitrary effects independently of the runtime's argument checks.
struct Probe {
    spec: ToolSpec,
    effects: Vec<Effect>,
}

impl Tool for Probe {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn effects(&self, _: &ToolCall) -> Result<Vec<Effect>, RunError> {
        Ok(self.effects.clone())
    }

    fn run<'a>(&'a self, _: &'a ToolCall) -> BoxFut<'a, Result<ToolOutput, RunError>> {
        Box::pin(async { Err(error("unexpected_dispatch")) })
    }
}

fn evidence(
    source: &str,
    reference: &str,
    retry: RetrySafety,
    effects: Vec<Effect>,
) -> Test<Vec<PreparedCall>> {
    let tool = Arc::new(Probe {
        spec: ToolSpec {
            name: "record_evidence".into(),
            description: String::new(),
            parameters: to_raw_value(&json!({}))?,
            retry,
        },
        effects,
    });
    let args = json!({
        "pack":"compat", "key":"versions", "source":source, "reference":reference,
        "quote":if source == "unavailable" { "" } else { "v1" },
        "reason":if source == "unavailable" { "No samples" } else { "" }
    });
    let item = Item {
        raw: to_raw_value(&json!({
            "type":"function_call", "name":"record_evidence", "call_id":"submit",
            "arguments":args.to_string()
        }))?,
    };
    Ok(prepare(&[tool], &[item], &mut HashSet::new())?)
}

#[test]
fn record_evidence_serializes_file_tool_and_unavailable_citations() -> Test {
    for (source, reference, effects) in [
        (
            "file",
            "src/clients.rs",
            vec![Effect::Read("src/clients.rs".into())],
        ),
        ("tool", "prior", vec![]),
        ("unavailable", "", vec![]),
    ] {
        let batch = evidence(source, reference, RetrySafety::CheckFirst, effects)?;
        assert!(matches!(
            batch.as_slice(),
            [PreparedCall {
                dispatch: Dispatch::Serial,
                ..
            }]
        ));
    }
    Ok(())
}

#[test]
fn record_evidence_rejects_forged_effects_and_automatic_retries() {
    let read = Effect::Read("file".into());
    for (source, reference, effects) in [
        ("file", "other", vec![read.clone()]),
        ("file", "file", vec![]),
        ("file", "file", vec![read.clone(), read.clone()]),
        ("file", "file", vec![Effect::Write("file".into())]),
        ("file", "../file", vec![Effect::Read("../file".into())]),
        ("tool", "file", vec![read.clone()]),
        ("tool", "file", vec![Effect::Unknown]),
        ("unavailable", "", vec![read.clone()]),
        ("unavailable", "file", vec![]),
        ("other", "file", vec![]),
    ] {
        assert!(evidence(source, reference, RetrySafety::CheckFirst, effects).is_err());
    }
    assert!(evidence("file", "file", RetrySafety::Repeatable, vec![read]).is_err());
    assert!(evidence("tool", "prior", RetrySafety::Repeatable, vec![]).is_err());
}
