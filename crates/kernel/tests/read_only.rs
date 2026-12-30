use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering::SeqCst},
};

use ievolve_core::*;
use ievolve_kernel::{Limits, definitions, run};
use ievolve_testkit::FakeModel;
use serde_json::{Value, json, value::to_raw_value};

mod control;

type Test = Result<(), Box<dyn std::error::Error>>;
const LIMITS: Limits = Limits {
    turns: 3,
    tokens: 4096,
    seconds: 30,
    usd_micros: 100,
};

struct Probe {
    spec: ToolSpec,
    runs: AtomicUsize,
    active: AtomicUsize,
    peak: AtomicUsize,
}

impl Probe {
    fn new() -> serde_json::Result<Arc<Self>> {
        Self::named("read", RetrySafety::Repeatable)
    }

    fn named(name: &str, retry: RetrySafety) -> serde_json::Result<Arc<Self>> {
        Ok(Arc::new(Self {
            spec: ToolSpec {
                name: name.into(),
                description: "Read a file.".into(),
                parameters: to_raw_value(&json!({
                    "type":"object", "properties":{"path":{"type":"string"}},
                    "required":["path"], "additionalProperties":false
                }))?,
                retry,
            },
            runs: AtomicUsize::default(),
            active: AtomicUsize::default(),
            peak: AtomicUsize::default(),
        }))
    }
}

impl Tool for Probe {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn independent_read(&self, effects: &[Effect]) -> bool {
        self.spec.name == "read" && matches!(effects, [Effect::Read(_)])
    }

    fn effects(&self, call: &ToolCall) -> Result<Vec<Effect>, RunError> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args {
            path: String,
        }
        let Args { path } = serde_json::from_str(call.arguments.get()).map_err(|_| RunError {
            code: "bad_path".into(),
        })?;
        Ok(match path.as_str() {
            "file_change" => vec![Effect::Write(path.into())],
            "wrong_target" => vec![Effect::Write("different".into())],
            "write" => vec![Effect::Read("a".into()), Effect::Write("b".into())],
            "unknown" => vec![Effect::Unknown],
            "none" => Vec::new(),
            _ => vec![Effect::Read(path.into())],
        })
    }

    fn run<'a>(&'a self, call: &'a ToolCall) -> BoxFut<'a, Result<ToolOutput, RunError>> {
        Box::pin(async move {
            self.runs.fetch_add(1, SeqCst);
            if call.call_id == "slow" {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
            if let Some(delay) = call.call_id.strip_prefix("fast-")
                && let Ok(ms) = delay.parse::<u64>()
            {
                tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                if ms == 80 {
                    CallMetrics::waited(std::time::Duration::from_millis(25));
                }
            }
            self.peak
                .fetch_max(self.active.fetch_add(1, SeqCst) + 1, SeqCst);
            tokio::task::yield_now().await;
            if call.call_id == "0" {
                tokio::task::yield_now().await;
            }
            self.active.fetch_sub(1, SeqCst);
            if call.call_id == "fail" {
                return Err(RunError { code: "io".into() });
            }
            Ok(ToolOutput {
                image: None,
                ok: call.call_id != "2",
                output: format!("result {}", call.call_id),
            })
        })
    }
}

fn item(value: Value) -> serde_json::Result<Item> {
    Ok(Item {
        raw: to_raw_value(&value)?,
    })
}

fn call(id: &str, path: &str) -> serde_json::Result<Item> {
    named_call(id, "read", path)
}

fn named_call(id: &str, name: &str, path: &str) -> serde_json::Result<Item> {
    item(json!({"type":"function_call", "name":name, "call_id":id,
        "arguments":json!({"path":path}).to_string()}))
}

fn finished(stop: Stop, input: u64) -> ModelEvent {
    ModelEvent::Finished {
        stop,
        usage: Usage {
            input,
            cached: input / 2,
            ..Usage::default()
        },
    }
}

fn request(
    model: &FakeModel,
    tools: &[Arc<dyn Tool>],
) -> Result<ModelRequest, Box<dyn std::error::Error>> {
    Ok(ModelRequest {
        model: "test".into(),
        effort: "medium".into(),
        max_output_tokens: 100,
        tools: definitions(tools)?,
        items: vec![model.encode(NewInput::User("question".into()))?],
    })
}

#[test]
fn advertises_strict_schemas_and_refuses_name_collisions() -> Test {
    let tool: Arc<dyn Tool> = Probe::new()?;
    let schemas = definitions(std::slice::from_ref(&tool))?;
    assert_eq!(schemas.len(), 1);
    let schema: Value = serde_json::from_str(schemas[0].get())?;
    assert_eq!(
        schema,
        json!({
            "type":"function", "name":"read", "description":"Read a file.",
        "strict":true, "parameters":tool.spec().parameters
        })
    );
    assert!(definitions(&[tool.clone(), tool]).is_err());
    Ok(())
}

#[tokio::test]
async fn reads_concurrently_and_keeps_the_exact_prefix_then_all_items_then_results() -> Test {
    let probe = Probe::new()?;
    let tools: Vec<Arc<dyn Tool>> = vec![probe.clone()];
    let mut items = vec![Item {
        raw: serde_json::from_str(r#"{ "type": "reasoning", "x": 1.00 }"#)?,
    }];
    for id in 0..9 {
        items.push(call(&id.to_string(), "a")?);
    }
    items.push(item(json!({"type":"future","data":42}))?);
    let mut turn: Vec<_> = items
        .iter()
        .cloned()
        .map(|item| Ok(ModelEvent::Item(item)))
        .collect();
    turn.push(Ok(finished(Stop::Complete, 10)));
    let model = FakeModel::new([
        turn,
        vec![
            Ok(ModelEvent::Text("answer".into())),
            Ok(ModelEvent::Item(item(
                json!({"type":"message","content":"answer"}),
            )?)),
            Ok(finished(Stop::Complete, 90)),
        ],
    ]);
    let initial = request(&model, &tools)?;
    let mut events = Vec::new();
    run(
        &model,
        &tools,
        initial.clone(),
        LIMITS,
        |u| Ok(u.input),
        |event| {
            events.push(event);
            Ok(())
        },
    )
    .await?;
    assert_eq!(probe.runs.load(SeqCst), 9);
    assert!((2..=4).contains(&probe.peak.load(SeqCst)));
    let requests = model.requests()?;
    assert_eq!(requests.len(), 2);
    for req in &requests {
        assert!(Arc::ptr_eq(&req.tools, &initial.tools));
        assert_eq!(req.model, initial.model);
        assert_eq!(req.effort, initial.effort);
        assert_eq!(req.max_output_tokens, initial.max_output_tokens);
    }
    assert_eq!(requests[0].items, initial.items);
    let mut expected = initial.items;
    expected.extend(items);
    for id in 0..9 {
        expected.push(model.encode(NewInput::ToolResult {
            call_id: id.to_string(),
            output: format!("result {id}"),
        })?);
    }
    assert_eq!(requests[1].items, expected);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, AgentEvent::Text(_)))
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, AgentEvent::ToolStarted { .. }))
            .count(),
        9
    );
    assert!(events.contains(&AgentEvent::ToolFinished {
        id: "2".into(),
        ok: false
    }));
    assert!(events.contains(&AgentEvent::Usage {
        tokens: Usage {
            input: 90,
            cached: 45,
            ..Usage::default()
        },
        usd_micros: Some(90),
    }));
    Ok(())
}

#[tokio::test]
async fn commands_and_writes_separate_parallel_reads_and_run_one_at_a_time_in_call_order() -> Test {
    let read = Probe::new()?;
    let tools: Vec<Arc<dyn Tool>> = vec![
        read.clone(),
        Probe::named("shell", RetrySafety::CheckFirst)?,
        Probe::named("process", RetrySafety::CheckFirst)?,
        Probe::named("edit", RetrySafety::CheckFirst)?,
        Probe::named("write", RetrySafety::CheckFirst)?,
        Probe::named("run_check", RetrySafety::CheckFirst)?,
    ];
    let items = [
        call("a", "a")?,
        call("b", "b")?,
        named_call("c", "shell", "unknown")?,
        named_call("d", "process", "unknown")?,
        named_call("g", "write", "file_change")?,
        named_call("h", "edit", "file_change")?,
        named_call("i", "run_check", "unknown")?,
        call("e", "e")?,
        call("f", "f")?,
    ];
    let mut turn: Vec<_> = items
        .iter()
        .cloned()
        .map(|item| Ok(ModelEvent::Item(item)))
        .collect();
    turn.push(Ok(finished(Stop::Complete, 1)));
    let model = FakeModel::new([
        turn,
        vec![
            Ok(ModelEvent::Text("done".into())),
            Ok(finished(Stop::Complete, 1)),
        ],
    ]);
    let mut events = Vec::new();
    let initial = request(&model, &tools)?;
    run(
        &model,
        &tools,
        initial.clone(),
        LIMITS,
        |_| Ok(1),
        |event| {
            match event {
                AgentEvent::ToolStarted { id, .. } => events.push(format!("+{id}")),
                AgentEvent::ToolFinished { id, .. } => events.push(format!("-{id}")),
                _ => {}
            }
            Ok(())
        },
    )
    .await?;
    assert_eq!(
        events,
        [
            "+a", "+b", "-a", "-b", "+c", "-c", "+d", "-d", "+g", "-g", "+h", "-h", "+i", "-i",
            "+e", "+f", "-e", "-f"
        ]
    );
    assert_eq!(read.peak.load(SeqCst), 2);
    let mut expected = initial.items;
    expected.extend(items);
    for id in ["a", "b", "c", "d", "g", "h", "i", "e", "f"] {
        expected.push(model.encode(NewInput::ToolResult {
            call_id: id.into(),
            output: format!("result {id}"),
        })?);
    }
    assert_eq!(model.requests()?[1].items, expected);
    Ok(())
}

#[tokio::test]
async fn interactions_run_in_order_even_when_nobody_answers() -> Test {
    let tools: Vec<Arc<dyn Tool>> = vec![
        Probe::new()?,
        Probe::named("ask_user", RetrySafety::Repeatable)?,
        Probe::named("update_plan", RetrySafety::Repeatable)?,
    ];
    let model = FakeModel::new([
        vec![
            Ok(ModelEvent::Item(call("1", "file")?)),
            Ok(ModelEvent::Item(named_call("2", "ask_user", "none")?)),
            Ok(ModelEvent::Item(named_call("3", "update_plan", "none")?)),
            Ok(ModelEvent::Item(call("4", "file")?)),
            Ok(finished(Stop::Complete, 1)),
        ],
        vec![
            Ok(ModelEvent::Text("done".into())),
            Ok(finished(Stop::Complete, 1)),
        ],
    ]);
    let mut events = Vec::new();
    run(
        &model,
        &tools,
        request(&model, &tools)?,
        LIMITS,
        |_| Ok(1),
        |event| {
            match event {
                AgentEvent::ToolStarted { id, .. } => events.push(format!("+{id}")),
                AgentEvent::ToolFinished { id, ok } => {
                    assert_eq!(ok, id != "2");
                    events.push(format!("-{id}"));
                }
                _ => {}
            }
            Ok(())
        },
    )
    .await?;
    assert_eq!(events, ["+1", "-1", "+2", "-2", "+3", "-3", "+4", "-4"]);
    let requests = model.requests()?;
    assert_eq!(requests.len(), 2);
    assert!(Arc::ptr_eq(&requests[0].tools, &requests[1].tools));
    assert!(
        requests[1]
            .items
            .contains(&model.encode(NewInput::ToolResult {
                call_id: "2".into(),
                output: "result 2".into()
            })?)
    );
    Ok(())
}

#[tokio::test]
async fn only_repeatable_interactions_can_have_no_effects_and_they_must_have_none() -> Test {
    for (name, retry, path) in [
        ("ask_user", RetrySafety::Repeatable, "a"),
        ("update_plan", RetrySafety::Repeatable, "a"),
        ("ask_user", RetrySafety::Repeatable, "write"),
        ("update_plan", RetrySafety::Repeatable, "unknown"),
        ("ask_user", RetrySafety::CheckFirst, "none"),
        ("update_plan", RetrySafety::CheckFirst, "none"),
        ("other", RetrySafety::Repeatable, "none"),
    ] {
        let probe = Probe::named(name, retry)?;
        let tools: Vec<Arc<dyn Tool>> = vec![probe.clone()];
        let model = FakeModel::new([vec![
            Ok(ModelEvent::Item(named_call("a", name, path)?)),
            Ok(finished(Stop::Complete, 1)),
        ]]);
        assert!(
            run(
                &model,
                &tools,
                request(&model, &tools)?,
                LIMITS,
                |_| Ok(1),
                |_| Ok(())
            )
            .await
            .is_err()
        );
        assert_eq!(probe.runs.load(SeqCst), 0);
    }
    Ok(())
}

#[tokio::test]
async fn commands_cannot_claim_read_access_or_opt_into_automatic_retries() -> Test {
    for (name, retry, path) in [
        ("edit", RetrySafety::Repeatable, "file_change"),
        ("write", RetrySafety::Repeatable, "file_change"),
        ("edit", RetrySafety::CheckFirst, "a"),
        ("write", RetrySafety::CheckFirst, "write"),
        ("edit", RetrySafety::CheckFirst, "unknown"),
        ("write", RetrySafety::CheckFirst, "wrong_target"),
        ("run_check", RetrySafety::Repeatable, "unknown"),
        ("run_check", RetrySafety::CheckFirst, "a"),
        ("run_check", RetrySafety::CheckFirst, "file_change"),
        ("other", RetrySafety::CheckFirst, "file_change"),
        ("shell", RetrySafety::Repeatable, "unknown"),
        ("shell", RetrySafety::CheckFirst, "a"),
        ("process", RetrySafety::CheckFirst, "write"),
        ("process", RetrySafety::CheckFirst, "none"),
        ("other", RetrySafety::CheckFirst, "unknown"),
    ] {
        let probe = Probe::named(name, retry)?;
        let read = Probe::new()?;
        let tools: Vec<Arc<dyn Tool>> = vec![read.clone(), probe.clone()];
        let model = FakeModel::new([vec![
            Ok(ModelEvent::Item(call("a", "a")?)),
            Ok(ModelEvent::Item(named_call("b", name, path)?)),
            Ok(finished(Stop::Complete, 1)),
        ]]);
        assert!(
            run(
                &model,
                &tools,
                request(&model, &tools)?,
                LIMITS,
                |_| Ok(1),
                |_| Ok(())
            )
            .await
            .is_err()
        );
        assert_eq!(probe.runs.load(SeqCst), 0);
        assert_eq!(read.runs.load(SeqCst), 0);
    }
    Ok(())
}

#[tokio::test]
async fn a_failed_command_prevents_later_dispatch_or_retry() -> Test {
    let shell = Probe::named("shell", RetrySafety::CheckFirst)?;
    let tools: Vec<Arc<dyn Tool>> = vec![shell.clone()];
    let model = FakeModel::new([vec![
        Ok(ModelEvent::Item(named_call("fail", "shell", "unknown")?)),
        Ok(ModelEvent::Item(named_call("later", "shell", "unknown")?)),
        Ok(finished(Stop::Complete, 1)),
    ]]);
    let result = run(
        &model,
        &tools,
        request(&model, &tools)?,
        LIMITS,
        |_| Ok(1),
        |_| Ok(()),
    )
    .await;
    assert_eq!(result, Err(RunError { code: "io".into() }));
    assert_eq!(shell.runs.load(SeqCst), 1);
    assert_eq!(model.requests()?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn discards_provisional_items_and_recovers_a_message_without_deltas() -> Test {
    let probe = Probe::new()?;
    let tools: Vec<Arc<dyn Tool>> = vec![probe.clone()];
    let model = FakeModel::new([vec![
        Ok(ModelEvent::Thinking("thinking".into())),
        Ok(ModelEvent::Text("old".into())),
        Ok(ModelEvent::Item(call("old", "a")?)),
        Ok(ModelEvent::Discarded),
        Ok(ModelEvent::Item(item(
            json!({"type":"message","role":"assistant",
            "content":[{"type":"output_text","text":"new"}]}),
        )?)),
        Ok(finished(Stop::Complete, 10)),
    ]]);
    let mut events = Vec::new();
    run(
        &model,
        &tools,
        request(&model, &tools)?,
        LIMITS,
        |_| Ok(1),
        |event| {
            events.push(event);
            Ok(())
        },
    )
    .await?;
    let visible: Vec<_> = events
        .into_iter()
        .filter(|e| !matches!(e, AgentEvent::Usage { .. }))
        .collect();
    assert_eq!(
        visible,
        [
            AgentEvent::Thinking("thinking".into()),
            AgentEvent::Text("old".into()),
            AgentEvent::Discarded,
            AgentEvent::Text("new".into()),
        ]
    );
    assert_eq!(probe.runs.load(SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn rejects_incomplete_or_invalid_batches_before_any_tool_runs() -> Test {
    let probe = Probe::new()?;
    let tools: Vec<Arc<dyn Tool>> = vec![probe.clone()];
    let end = Ok(finished(Stop::Complete, 1));
    let bad = |name: &str, args: &str, status: &str| {
        item(json!({"type":"function_call","call_id":"bad","name":name,
            "arguments":args,"status":status}))
        .map(ModelEvent::Item)
    };
    for rest in [
        vec![],
        vec![Err(ModelError::Interrupted)],
        vec![Ok(finished(Stop::OutputLimit, 1))],
        vec![Ok(finished(Stop::Filtered, 1))],
        vec![Ok(ModelEvent::Item(call("a", "a")?)), end.clone()],
        vec![Ok(ModelEvent::Item(call("b", "write")?)), end.clone()],
        vec![Ok(ModelEvent::Item(call("b", "unknown")?)), end.clone()],
        vec![Ok(ModelEvent::Item(call("b", "none")?)), end.clone()],
        vec![Ok(bad("read", "{", "completed")?), end.clone()],
        vec![Ok(bad("read", r#"["a"]"#, "completed")?), end.clone()],
        vec![
            Ok(bad("shell", r#"{"path":"a"}"#, "completed")?),
            end.clone(),
        ],
        vec![Ok(bad("read", r#"{"path":"a"}"#, "incomplete")?), end],
    ] {
        let mut turn = vec![Ok(ModelEvent::Item(call("a", "a")?))];
        turn.extend(rest);
        let model = FakeModel::new([turn]);
        assert!(
            run(
                &model,
                &tools,
                request(&model, &tools)?,
                LIMITS,
                |_| Ok(1),
                |_| Ok(())
            )
            .await
            .is_err()
        );
        assert_eq!(probe.runs.load(SeqCst), 0);
        assert_eq!(model.requests()?.len(), 1);
    }
    Ok(())
}

#[tokio::test]
async fn limits_prevent_further_requests_and_tool_calls() -> Test {
    for (turns, usd_micros, sent, code) in [
        (0, 20, 0, "turn_limit"),
        (2, 0, 0, "cost_limit"),
        (1, 20, 1, "turn_limit"),
        (3, 5, 1, "cost_limit"),
        (3, 19, 2, "cost_limit"),
        (3, 20, 2, "cost_limit"),
    ] {
        let probe = Probe::new()?;
        let tools: Vec<Arc<dyn Tool>> = vec![probe.clone()];
        let model = FakeModel::new([
            vec![
                Ok(ModelEvent::Item(call("a", "a")?)),
                Ok(finished(Stop::Complete, 10)),
            ],
            vec![
                Ok(ModelEvent::Item(call("b", "b")?)),
                Ok(finished(Stop::Complete, 10)),
            ],
        ]);
        let limits = Limits {
            turns,
            usd_micros,
            ..LIMITS
        };
        let result = run(
            &model,
            &tools,
            request(&model, &tools)?,
            limits,
            |u| Ok(u.input),
            |_| Ok(()),
        )
        .await;
        assert_eq!(result, Err(RunError { code: code.into() }));
        assert_eq!(model.requests()?.len(), sent);
        assert_eq!(probe.runs.load(SeqCst), sent.saturating_sub(1));
    }
    Ok(())
}

#[tokio::test]
async fn reports_all_completed_reads_before_stopping_on_a_tool_error() -> Test {
    let tools: Vec<Arc<dyn Tool>> = vec![Probe::new()?];
    let model = FakeModel::new([vec![
        Ok(ModelEvent::Item(call("fail", "a")?)),
        Ok(ModelEvent::Item(call("other", "b")?)),
        Ok(finished(Stop::Complete, 1)),
    ]]);
    let mut finished = Vec::new();
    let result = run(
        &model,
        &tools,
        request(&model, &tools)?,
        LIMITS,
        |_| Ok(1),
        |event| {
            if let AgentEvent::ToolFinished { id, ok } = event {
                finished.push((id, ok));
            }
            Ok(())
        },
    )
    .await;
    assert_eq!(result, Err(RunError { code: "io".into() }));
    assert_eq!(finished, [("fail".into(), false), ("other".into(), true)]);
    assert_eq!(model.requests()?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn provider_errors_cannot_expose_arbitrary_text() -> Test {
    for (code, expected) in [
        ("cost_limit", "cost_limit"),
        ("token_limit", "token_limit"),
        ("time_limit", "time_limit"),
        ("turn_limit", "turn_limit"),
        ("private", "request_rejected"),
    ] {
        let model = FakeModel::new([vec![Err(ModelError::Rejected {
            code: code.into(),
            message: "sensitive".into(),
        })]]);
        let result = run(
            &model,
            &[],
            request(&model, &[])?,
            LIMITS,
            |_| Ok(1),
            |_| Ok(()),
        )
        .await;
        assert_eq!(
            result,
            Err(RunError {
                code: expected.into()
            })
        );
    }
    Ok(())
}

#[tokio::test]
async fn checks_tokens_and_time_before_requests_and_before_dispatch() -> Test {
    for (tokens, seconds, sent, expected) in [
        (0, 1, 0, "token_limit"),
        (10, 0, 0, "time_limit"),
        (9, 1, 1, "token_limit"),
        (10, 1, 1, "token_limit"),
        (20, 1, 2, "token_limit"),
    ] {
        let probe = Probe::new()?;
        let tools: Vec<Arc<dyn Tool>> = vec![probe.clone()];
        let turn = |id| -> serde_json::Result<_> {
            Ok(vec![
                Ok(ModelEvent::Item(call(id, "a")?)),
                Ok(ModelEvent::Finished {
                    stop: Stop::Complete,
                    usage: Usage {
                        input: 7,
                        cached: 3,
                        cache_write: 2,
                        output: 3,
                        reasoning: 2,
                    },
                }),
            ])
        };
        let model = FakeModel::new([turn("one")?, turn("two")?]);
        let mut receipts = 0;
        let result = run(
            &model,
            &tools,
            request(&model, &tools)?,
            Limits {
                tokens,
                seconds,
                ..LIMITS
            },
            |_| Ok(1),
            |event| {
                if matches!(event, AgentEvent::Usage { .. }) {
                    receipts += 1;
                }
                Ok(())
            },
        )
        .await;
        assert_eq!(
            result,
            Err(RunError {
                code: expected.into()
            })
        );
        assert_eq!(model.requests()?.len(), sent);
        assert_eq!(receipts, sent);
        assert_eq!(probe.runs.load(SeqCst), sent.saturating_sub(1));
    }
    Ok(())
}

#[tokio::test]
async fn token_addition_cannot_wrap() -> Test {
    let model = FakeModel::new([vec![
        Ok(ModelEvent::Text("answer".into())),
        Ok(ModelEvent::Finished {
            stop: Stop::Complete,
            usage: Usage {
                input: u64::MAX,
                output: 1,
                ..Usage::default()
            },
        }),
    ]]);
    let result = run(
        &model,
        &[],
        request(&model, &[])?,
        Limits {
            tokens: u64::MAX,
            ..LIMITS
        },
        |_| Ok(0),
        |_| Ok(()),
    )
    .await;
    assert_eq!(
        result,
        Err(RunError {
            code: "token_limit".into()
        })
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn deadline_allows_an_active_write_to_finish_but_blocks_the_next_action() -> Test {
    for second in [true, false] {
        let probe = Probe::named("write", RetrySafety::CheckFirst)?;
        let tools: Vec<Arc<dyn Tool>> = vec![probe.clone()];
        let mut turn = vec![Ok(ModelEvent::Item(named_call(
            "slow",
            "write",
            "file_change",
        )?))];
        if second {
            turn.push(Ok(ModelEvent::Item(named_call(
                "later",
                "write",
                "file_change",
            )?)));
        }
        turn.push(Ok(finished(Stop::Complete, 1)));
        let model = FakeModel::new([turn]);
        let mut done = Vec::new();
        let result = run(
            &model,
            &tools,
            request(&model, &tools)?,
            Limits {
                seconds: 1,
                ..LIMITS
            },
            |_| Ok(1),
            |event| {
                if let AgentEvent::ToolFinished { id, ok } = event {
                    done.push((id, ok));
                }
                Ok(())
            },
        )
        .await;
        assert_eq!(done, [("slow".into(), true)]);
        assert_eq!(probe.runs.load(SeqCst), 1);
        assert_eq!(model.requests()?.len(), 1);
        assert_eq!(
            result,
            Err(RunError {
                code: "time_limit".into()
            })
        );
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn repair_reuses_the_original_subsecond_deadline() -> Test {
    use std::time::Duration;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(400);
    tokio::time::advance(Duration::from_millis(400)).await;
    let model = FakeModel::new([vec![
        Ok(ModelEvent::Text("unexpected".into())),
        Ok(finished(Stop::Complete, 1)),
    ]]);
    let result = ievolve_kernel::run_until(
        &model,
        &[],
        request(&model, &[])?,
        Limits {
            seconds: 1,
            ..LIMITS
        },
        |_| Ok(1),
        |_| Ok(()),
        deadline.into_std(),
    )
    .await;
    assert_eq!(
        result,
        Err(RunError {
            code: "time_limit".into()
        })
    );
    assert!(model.requests()?.is_empty());
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn streaming_deadline_includes_setup_and_cancels_the_stream() -> Test {
    use std::time::Duration;
    struct Slow(Arc<AtomicUsize>);
    struct Stream(Arc<AtomicUsize>);
    impl ModelProvider for Slow {
        fn encode(&self, _: NewInput) -> Result<Item, ModelError> {
            Err(ModelError::InvalidItem)
        }
        fn stream<'a>(
            &'a self,
            _: &'a ModelRequest,
        ) -> BoxFut<'a, Result<Box<dyn ModelStream>, ModelError>> {
            Box::pin(async move {
                tokio::time::sleep(Duration::from_millis(750)).await;
                Ok(Box::new(Stream(self.0.clone())) as Box<dyn ModelStream>)
            })
        }
    }
    impl ModelStream for Stream {
        fn next(&mut self) -> BoxFut<'_, Option<Result<ModelEvent, ModelError>>> {
            Box::pin(async {
                tokio::time::sleep(Duration::from_millis(750)).await;
                Some(Ok(finished(Stop::Complete, 1)))
            })
        }
    }
    impl Drop for Stream {
        fn drop(&mut self) {
            self.0.fetch_add(1, SeqCst);
        }
    }
    let model = Slow(Arc::default());
    let result = run(
        &model,
        &[],
        request(&FakeModel::new([]), &[])?,
        Limits {
            seconds: 1,
            ..LIMITS
        },
        |_| Ok(1),
        |_| Ok(()),
    )
    .await;
    assert_eq!(
        result,
        Err(RunError {
            code: "time_limit".into()
        })
    );
    assert_eq!(model.0.load(SeqCst), 1);
    Ok(())
}
