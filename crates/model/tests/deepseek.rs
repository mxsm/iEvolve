//! Sanitized, stateless Responses exchanges. The optional live test uses only
//! a synthetic tool result and never reads a project or changes the keyring.
use ievolve_core::{
    Item, ItemKind, ModelError, ModelEvent, ModelProvider, ModelRequest, NewInput, Stop,
};
use ievolve_model::{
    encode,
    openai::{
        Authorized, OpenAi, PriceTable, Rates,
        deepseek::{self, FLASH, PRO},
    },
};
use serde_json::{Value, json};
use std::time::Duration;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn prices() -> PriceTable {
    // Test-only upper bounds while exercising the transport in isolation.
    let mut table = PriceTable::default();
    for (model, input, output) in [(FLASH, 30, 120), (PRO, 132, 396)] {
        table.models.insert(
            model.into(),
            Rates {
                input_cents: input,
                cached_cents: input,
                output_cents: output,
            },
        );
    }
    table
}

fn provider(server: &MockServer) -> Test<OpenAi> {
    Ok(OpenAi::deepseek(
        &server.uri(),
        |request| {
            Ok(Authorized {
                key: "fixture".into(),
                request,
            })
        },
        prices(),
        |_| {},
    )?)
}

fn request(model: &str) -> Test<ModelRequest> {
    let tool = json!({"type":"function", "name":"read_marker", "description":"Return the test marker.",
        "parameters":{"type":"object","properties":{},"additionalProperties":false,"required":[]},"strict":true});
    Ok(ModelRequest {
        model:model.into(),effort:"low".into(),max_output_tokens:256,
        items:vec![encode(NewInput::Guidance("You are testing a synthetic tool. Follow the user's instructions exactly.".into()))?,
            encode(NewInput::User("First call read_marker once. When you receive its result, answer with only the marker.".into()))?],
        tools:vec![serde_json::value::to_raw_value(&tool)?].into(),
    })
}

fn complete(items: Value) -> String {
    let frame = json!({"type":"response.completed","response":{"status":"completed","output":items,
        "usage":{"input_tokens":24,"input_tokens_details":{"cached_tokens":4},"output_tokens":9,
        "output_tokens_details":{"reasoning_tokens":4,"safety_tokens":0}}}});
    format!("event: response.completed\ndata: {frame}\n\n")
}

async fn reply(server: &MockServer, body: String) {
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "text/event-stream"))
        .up_to_n_times(1)
        .expect(1)
        .mount(server)
        .await;
}

async fn exchange(client: &OpenAi, req: &ModelRequest) -> Test<Vec<Item>> {
    let mut stream = client.stream(req).await?;
    let mut items = vec![];
    while let Some(event) = stream.next().await {
        match event? {
            ModelEvent::Text(_) => {}
            ModelEvent::Item(item) => items.push(item),
            ModelEvent::Finished {
                stop: Stop::Complete,
                usage,
            } => {
                assert!(usage.input > 0 && usage.output > 0);
                return Ok(items);
            }
            ModelEvent::Thinking(_) => {
                return Err("raw reasoning entered the display stream".into());
            }
            ModelEvent::Discarded => items.clear(),
            ModelEvent::Finished { .. } => return Err("unexpected stop".into()),
        }
    }
    Err("missing terminal frame".into())
}

fn tool_result(req: &mut ModelRequest, items: Vec<Item>) -> Test {
    let mut calls = Vec::new();
    for item in &items {
        if let ItemKind::ToolCall {
            name,
            call_id,
            arguments,
        } = item.kind()?
        {
            assert!(
                name == "read_marker" && serde_json::from_str::<Value>(&arguments)? == json!({})
            );
            calls.push(call_id);
        }
    }
    assert_eq!(calls.len(), 1);
    req.items.extend(items);
    req.items.push(encode(NewInput::ToolResult {
        call_id: calls.remove(0),
        output: "violet-27".into(),
    })?);
    Ok(())
}

#[tokio::test]
async fn both_models_replay_reasoning_and_tool_results_without_openai_fields() -> Test {
    for model in [FLASH, PRO] {
        let server = MockServer::start().await;
        let client = provider(&server)?;
        let mut req = request(model)?;
        let tool = json!([
            {"type":"reasoning","id":"r","encrypted_content":"opaque-provider-field","summary":[],"content":[{"type":"reasoning_text","text":"fixture"}]},
            {"type":"function_call","status":"completed","name":"read_marker","arguments":"{}","call_id":"fixture-1"}]);
        let marker = json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"你好 violet-27"}]}]);
        reply(&server, format!("data: {{\"type\":\"response.reasoning_text.delta\",\"delta\":\"private fixture\"}}\n\n{}",complete(tool))).await;
        reply(
            &server,
            format!(
                "data: {{\"type\":\"response.output_text.delta\",\"delta\":\"你好\"}}\n\n{}",
                complete(marker)
            ),
        )
        .await;
        let calls = exchange(&client, &req).await?;
        tool_result(&mut req, calls)?;
        let items = exchange(&client, &req).await?;
        assert!(
            items
                .iter()
                .any(|item| item.raw.get().contains("你好 violet-27"))
        );
        let log = server.received_requests().await.ok_or("requests")?;
        assert_eq!(log.len(), 2);
        assert_eq!(log[1].body, deepseek::body(&req)?);
        let sent: Value = serde_json::from_slice(&log[1].body)?;
        assert_eq!(sent["input"][0]["role"], "system");
        assert!(sent["input"][2].get("encrypted_content").is_none());
        assert!(sent["input"][2].get("summary").is_none());
        assert_eq!(sent["input"][2]["content"][0]["text"], "fixture");
        assert_eq!(sent["input"][3]["call_id"], sent["input"][4]["call_id"]);
        assert_eq!(sent["input"][4]["output"], "violet-27");
        assert_eq!(sent["reasoning"]["effort"], "low");
        for key in ["store", "include", "previous_response_id"] {
            assert!(sent.get(key).is_none());
        }
        assert!(client.count_tokens(&req).await.is_err());
    }
    Ok(())
}

#[tokio::test]
async fn interruptions_never_release_calls_and_dropping_the_stream_cancels_retries() -> Test {
    let server = MockServer::start().await;
    let client = provider(&server)?;
    let req = request(FLASH)?;
    reply(&server, "data: {\"type\":\"response.output_text.delta\",\"delta\":\"draft\"}\n\ndata: {\"type\":\"response.output_item.done\",\"item\":{\"type\":\"function_call\",\"name\":\"read_marker\",\"arguments\":\"{}\",\"call_id\":\"never\"}}\n\n".into()).await;
    let mut stream = client.stream(&req).await?;
    assert!(matches!(stream.next().await, Some(Ok(ModelEvent::Text(_)))));
    assert!(matches!(
        stream.next().await,
        Some(Ok(ModelEvent::Discarded))
    ));
    drop(stream);
    tokio::time::sleep(Duration::from_millis(1150)).await;
    assert_eq!(server.received_requests().await.ok_or("requests")?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn rejects_cross_provider_models_before_auth_and_unsupported_images() -> Test {
    let server = MockServer::start().await;
    let client = provider(&server)?;
    let openai = OpenAi::new(
        &server.uri(),
        |_| panic!("must not authorize"),
        prices(),
        |_| {},
    )?;
    assert!(openai.stream(&request(FLASH)?).await.is_err());
    assert!(client.stream(&request("gpt-6.1-terra")?).await.is_err());
    let mut req = request(FLASH)?;
    req.items.push(encode(NewInput::Pictures {
        text: "image".into(),
        images: vec!["data:image/png;base64,AA==".into()],
    })?);
    assert!(deepseek::body(&req).is_ok());
    req.model = PRO.into();
    assert!(
        matches!(deepseek::body(&req),Err(ModelError::NeedsUser{code}) if code=="images_unsupported")
    );
    req.items.pop();
    req.effort = "medium".into();
    assert!(deepseek::body(&req).is_err());
    req.effort = "none".into();
    req.items.push(serde_json::from_value(
        json!({"type":"reasoning","encrypted_content":"opaque"}),
    )?);
    assert!(deepseek::body(&req).is_err());
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
#[ignore = "paid synthetic check, requires an explicitly supplied DeepSeek credential file"]
async fn live_deepseek_tool_round_trip() -> Test {
    use secrecy::{ExposeSecret, SecretString};
    let file =
        std::env::var_os("IEVOLVE_TEST_DEEPSEEK_KEY_FILE").ok_or("missing credential file")?;
    let contents = SecretString::from(std::fs::read_to_string(file)?);
    let key = SecretString::from(
        contents
            .expose_secret()
            .trim()
            .trim_start_matches('\u{feff}'),
    );
    let client = OpenAi::deepseek(
        "https://api.deepseek.com",
        move |request| {
            Ok(Authorized {
                key: key.clone(),
                request,
            })
        },
        prices(),
        |event| match event {
            ievolve_model::openai::Report::Failure { status, .. } => {
                println!("Attempt failed (HTTP {status:?})")
            }
            ievolve_model::openai::Report::Usage { usage, .. } => {
                println!("{} input, {} output tokens", usage.input, usage.output)
            }
            _ => {}
        },
    )?;
    println!("Checking model availability");
    let models = client.list_models().await?;
    for model in [FLASH, PRO] {
        assert!(models.iter().any(|id| id == model));
        let mut req = request(model)?;
        println!("{model} requesting a tool");
        let calls = exchange(&client, &req).await?;
        tool_result(&mut req, calls)?;
        println!("{model} returning synthetic output");
        let items = exchange(&client, &req).await?;
        assert!(items.iter().any(|i| i.raw.get().contains("violet-27")));
        println!("{model} completed a synthetic tool exchange");
    }
    Ok(())
}
