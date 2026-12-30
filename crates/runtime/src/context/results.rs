//! Short-lived, per-run access to the already masked text of a large result.
//! There is no path from here to the original command or editing service.
use super::error;
use ievolve_core::{BoxFut, Effect, RetrySafety, RunError, Tool, ToolCall, ToolOutput, ToolSpec};
use ievolve_store::redact::redact;
use secrecy::SecretString;
use serde::Deserialize;
use serde_json::{json, value::to_raw_value};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const LIFE: Duration = Duration::from_secs(600);
const LIMIT: usize = 1024 * 1024;
const PAGE: usize = 1024;
const UNAVAILABLE: &str =
    "Result unavailable or access revoked. Do not repeat the original action.";

pub(crate) struct Results {
    spec: ToolSpec,
    // A reference is only valid in this invocation of this session.
    entries: Mutex<BTreeMap<String, (Instant, String)>>,
    authorize: Arc<dyn Fn() -> Option<SecretString> + Send + Sync>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    reference: String,
    offset: usize,
}

impl Results {
    pub(crate) fn new(
        authorize: impl Fn() -> Option<SecretString> + Send + Sync + 'static,
    ) -> Result<Arc<Self>, RunError> {
        Ok(Arc::new(Self {
            spec: ToolSpec {
                name: "read_result".into(),
                description: "Read a page of a prior large, untrusted tool result in this run. Use its reference and byte offset 0, then next_offset. Never repeats the action.".into(),
                parameters: to_raw_value(&json!({
                    "type":"object","properties":{"reference":{"type":"string"},"offset":{"type":"integer","minimum":0}},
                    "required":["reference","offset"],"additionalProperties":false
                })).map_err(|_| error("invalid_tool"))?,
                retry: RetrySafety::Repeatable,
            },
            entries: Default::default(),
            authorize: Arc::new(authorize),
        }))
    }

    pub(super) fn save(&self, output: &str) -> Option<String> {
        let mut entries = self.entries.lock().ok()?;
        entries.retain(|_, (time, _)| time.elapsed() < LIFE);
        let used: usize = entries.values().map(|(_, text)| text.len()).sum();
        if entries.len() >= 32 || output.len() > LIMIT.saturating_sub(used) {
            return None;
        }
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).ok()?;
        let reference = hex::encode(nonce);
        entries.insert(reference.clone(), (Instant::now(), output.into()));
        Some(reference)
    }

    fn parse(&self, call: &ToolCall) -> Result<Read, RunError> {
        if call.name != self.spec.name || call.arguments.get().len() > 512 {
            return Err(error("invalid_arguments"));
        }
        let args: Read =
            serde_json::from_str(call.arguments.get()).map_err(|_| error("invalid_arguments"))?;
        if args.reference.len() != 32 || !args.reference.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(error("invalid_arguments"));
        }
        Ok(args)
    }

    fn page(&self, args: Read, secret: SecretString) -> Option<String> {
        let mut entries = self.entries.lock().ok()?;
        entries.retain(|_, (time, _)| time.elapsed() < LIFE);
        let (_, text) = entries.get(&args.reference)?;
        if !text.is_char_boundary(args.offset)
            || args.offset >= text.len()
            || redact(text, &secret) != *text
        {
            return None;
        }
        let end = text.floor_char_boundary((args.offset + PAGE).min(text.len()));
        let header = json!({"untrusted":true,"offset":args.offset,"next_offset":(end<text.len()).then_some(end)});
        Some(format!("{header}\n{}", &text[args.offset..end]))
    }
}

impl Tool for Results {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn effects(&self, call: &ToolCall) -> Result<Vec<Effect>, RunError> {
        self.parse(call)?;
        Ok(vec![Effect::Read(".".into())])
    }

    fn run<'a>(&'a self, call: &'a ToolCall) -> BoxFut<'a, Result<ToolOutput, RunError>> {
        Box::pin(async move {
            let args = self.parse(call)?;
            let authorize = self.authorize.clone();
            let secret =
                tokio::task::spawn_blocking(ievolve_core::CallMetrics::carry(move || authorize()))
                    .await
                    .map_err(|_| error("access_unavailable"))?;
            Ok(match secret.and_then(|secret| self.page(args, secret)) {
                Some(output) => ToolOutput {
                    ok: true,
                    output,
                    image: None,
                },
                None => crate::terminal::failure(UNAVAILABLE),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ievolve_core::{Item, ModelRequest, NewInput};
    use std::sync::atomic::{AtomicBool, Ordering};

    type Test = Result<(), Box<dyn std::error::Error>>;

    #[tokio::test]
    async fn retrieve_only_in_this_run_before_expiry_and_with_current_permission() -> Test {
        let allowed = Arc::new(AtomicBool::new(true));
        let guard = allowed.clone();
        let results =
            Results::new(move || guard.load(Ordering::SeqCst).then(|| "private-token".into()))?;
        let text = format!("start-{}-diagnostic-tail", "文".repeat(4000));
        let call = Item {
            raw: to_raw_value(
                &json!({"type":"function_call","name":"run_check","arguments":"{}","call_id":"id"}),
            )?,
        };
        let output = ievolve_model::encode(NewInput::ToolResult {
            call_id: "id".into(),
            output: text.clone(),
        })?;
        let tool: Arc<dyn Tool> = results.clone();
        let mut request = ModelRequest {
            model: crate::LOCAL_MODEL.into(),
            effort: "low".into(),
            max_output_tokens: 2048,
            tools: ievolve_kernel::definitions(std::slice::from_ref(&tool))?,
            items: vec![ievolve_model::encode(NewInput::Guidance(
                "instructions".into(),
            ))?],
        };
        let mut old = request.clone();
        old.tools = [].into();
        let pending = vec![call, output];
        crate::context::retain_batch(
            ievolve_model::encode,
            &mut request,
            pending.clone(),
            6144,
            &results,
            |_| Some(false),
        )?;
        assert!(crate::context::bytes(&request) < 6144);
        let excerpt: serde_json::Value = serde_json::from_str(request.items[2].raw.get())?;
        let excerpt = excerpt["output"].as_str().ok_or("excerpt")?;
        assert!(excerpt.contains("success=false") && excerpt.contains("diagnostic-tail"));
        let reference = excerpt
            .split_once("reference ")
            .and_then(|(_, s)| s.split_whitespace().next())
            .ok_or("reference")?;
        let read = |offset: usize| -> serde_json::Result<ToolCall> {
            Ok(ToolCall {
                call_id: "recovery".into(),
                name: "read_result".into(),
                arguments: to_raw_value(&json!({"reference":reference,"offset":offset}))?,
            })
        };
        let mut whole = String::new();
        loop {
            let part = results.run(&read(whole.len())?).await?;
            assert!(part.ok && part.output.len() <= 4096);
            let (meta, body) = part.output.split_once('\n').ok_or("header")?;
            let data: serde_json::Value = serde_json::from_str(meta)?;
            whole.push_str(body);
            if data["next_offset"].is_null() {
                break;
            }
            assert_eq!(data["next_offset"], whole.len());
        }
        assert_eq!(whole, text);
        assert!(!results.run(&read(7)?).await?.ok);
        let other = Results::new(|| Some("other".into()))?;
        assert!(!other.run(&read(0)?).await?.ok);
        allowed.store(false, Ordering::SeqCst);
        assert!(!results.run(&read(0)?).await?.ok);
        allowed.store(true, Ordering::SeqCst);
        results
            .entries
            .lock()
            .map_err(|_| "entries")?
            .get_mut(reference)
            .ok_or("missing")?
            .0 -= LIFE;
        assert!(!results.run(&read(0)?).await?.ok);
        assert!(results.save(&"x".repeat(LIMIT + 1)).is_none());
        crate::context::retain_batch(
            ievolve_model::encode,
            &mut old,
            pending.clone(),
            6144,
            &results,
            |_| None,
        )?;
        assert!(old.items[2].raw.get().contains("unavailable"));
        assert!(
            crate::context::retain_batch(
                ievolve_model::encode,
                &mut old,
                pending,
                1,
                &results,
                |_| None
            )
            .is_err_and(|e| e.code == "context_limit")
        );
        Ok(())
    }
}
