use super::*;
use crate::openai::{Authorized, DEFAULT_MODEL, PriceTable, guidance};
use ievolve_core::{ModelEvent, ModelProvider, NewInput, Stop, Usage};
use serde_json::Value;
use std::sync::mpsc::channel;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn request() -> Result<ModelRequest> {
    Ok(ModelRequest {
        model: LOCAL_MODEL.into(),
        effort: LOCAL_EFFORT.into(),
        items: vec![
            crate::encode(NewInput::Guidance("test instructions".into()))?,
            crate::encode(NewInput::User("hello".into()))?,
        ],
        tools: vec![serde_json::from_str(
            r#"{ "type":"function", "name":"read", "parameters":{"type":"object"} }"#,
        )?]
        .into(),
        max_output_tokens: 150,
    })
}

async fn drain(
    client: &OpenAi,
    req: &ModelRequest,
) -> std::result::Result<Vec<ModelEvent>, ModelError> {
    let mut stream = client.stream(req).await?;
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        events.push(event?);
    }
    Ok(events)
}

#[test]
fn local_usage_is_validated_and_free() {
    let table = PriceTable::default();
    let mut usage = Usage {
        input: 7,
        output: 2,
        ..Usage::default()
    };
    assert_eq!(table.estimate(LOCAL_MODEL, &usage), Ok(0));
    usage.reasoning = 3;
    assert!(table.estimate(LOCAL_MODEL, &usage).is_err());
    usage.reasoning = 0;
    usage.cached = 8;
    assert!(table.estimate(LOCAL_MODEL, &usage).is_err());
}

#[tokio::test]
async fn only_the_pinned_model_is_allowed_and_never_authorized_for_cloud() -> Result {
    let server = MockServer::start().await;
    let mut local = OpenAi::ollama(|_| panic!("invalid model"), |_| {})?;
    assert_eq!(local.base.as_str(), "http://127.0.0.1:11434/v1/");
    local.base = server.uri().parse()?;
    let (authorized, attempts) = channel();
    let cloud = OpenAi::new(
        &server.uri(),
        move |request| {
            let _ = authorized.send(());
            Ok(Authorized {
                key: "synthetic".into(),
                request,
            })
        },
        PriceTable::default(),
        |_| {},
    )?;
    let mut req = request()?;
    assert!(cloud.stream(&req).await.is_err());
    assert!(cloud.count_tokens(&req).await.is_err());
    assert!(local.count_tokens(&req).await.is_err());
    req.effort = "high".into();
    assert!(local_body(&req).is_err());
    assert!(local.stream(&req).await.is_err());
    req.effort = LOCAL_EFFORT.into();
    for model in [
        DEFAULT_MODEL,
        "qwen3:cloud",
        "qwen3:1.7b:cloud",
        "qwen3",
        "",
    ] {
        req.model = model.into();
        assert!(local_body(&req).is_err());
        assert!(local.stream(&req).await.is_err());
        if model.ends_with(":cloud") {
            assert!(cloud.count_tokens(&req).await.is_err());
        }
    }
    assert!(attempts.try_recv().is_err());
    Ok(())
}

#[tokio::test]
async fn authorization_cannot_substitute_a_local_request_on_the_cloud_path() -> Result {
    let server = MockServer::start().await;
    let mut req = request()?;
    let local = req.clone();
    let cloud = OpenAi::new(
        &server.uri(),
        move |_| {
            Ok(Authorized {
                key: "synthetic".into(),
                request: Some(local.clone()),
            })
        },
        PriceTable::default(),
        |_| {},
    )?;
    req.model = DEFAULT_MODEL.into();
    assert!(cloud.count_tokens(&req).await.is_err());
    assert!(drain(&cloud, &req).await.is_err());
    assert!(
        server
            .received_requests()
            .await
            .ok_or("recordings")?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn revalidate_after_sanitization_before_sending() -> Result {
    let server = MockServer::start().await;
    let mut client = OpenAi::ollama(
        |req| {
            let mut changed = req.clone();
            changed.model = "qwen3:cloud".into();
            Ok(changed)
        },
        |_| {},
    )?;
    client.base = server.uri().parse()?;
    assert_eq!(
        drain(&client, &request()?).await,
        Err(ModelError::NeedsUser {
            code: "model_unavailable".into()
        })
    );
    assert!(
        server
            .received_requests()
            .await
            .ok_or("recordings")?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn local_request_matches_wire_with_no_credentials_and_preserves_streamed_tools() -> Result {
    let server = MockServer::start().await;
    let call = r#"{ "type":"function_call", "name":"read", "call_id":"local", "arguments":"{}" }"#;
    let sse = format!(
        "data: {{\"type\":\"response.output_text.delta\",\"delta\":\"hello\"}}\n\ndata: {{\"type\":\"response.completed\",\"response\":{{\"status\":\"completed\",\"output\":[{call}],\"usage\":{{\"input_tokens\":7,\"input_tokens_details\":{{\"cached_tokens\":1}},\"output_tokens\":2,\"output_tokens_details\":{{\"reasoning_tokens\":0}}}}}}}}\n\n"
    );
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(sse, "text/event-stream"))
        .expect(1)
        .mount(&server)
        .await;
    let (tx, rx) = channel();
    let (before, sent) = channel();
    let mut client = OpenAi::ollama(
        move |req| {
            let mut masked = req.clone();
            masked.items[1] = crate::encode(NewInput::User("[masked]".into()))?;
            let _ = before.send(local_body(&masked)?);
            Ok(masked)
        },
        move |report| {
            let _ = tx.send(report);
        },
    )?;
    client.base = server.uri().parse()?;
    let req = request()?;
    let events = drain(&client, &req).await?;
    let [
        ModelEvent::Text(text),
        ModelEvent::Item(item),
        ModelEvent::Finished {
            stop: Stop::Complete,
            usage,
        },
    ] = events.as_slice()
    else {
        panic!("unexpected events")
    };
    assert_eq!(text, "hello");
    assert_eq!(item.raw.get(), call);
    assert_eq!((usage.input, usage.cached, usage.output), (7, 1, 2));
    assert!(
        matches!(rx.try_recv()?,Report::Usage{usd_micros:0, usage: billed, ..} if billed == *usage)
    );
    let wire = &server.received_requests().await.ok_or("recordings")?[0];
    assert!(!wire.headers.contains_key("authorization"));
    assert_eq!(wire.body, sent.try_recv()?);
    assert!(sent.try_recv().is_err());
    assert_ne!(wire.body, local_body(&req)?);
    let body: Value = serde_json::from_slice(&wire.body)?;
    assert_eq!(body["model"], LOCAL_MODEL);
    assert_eq!(serde_json::to_value(&req.items[0])?["role"], "developer");
    assert_eq!(body["input"][0]["role"], "system");
    assert_eq!(body["input"][0]["content"], "test instructions");
    assert_eq!(body["input"][1]["content"], "[masked]");
    assert_eq!(body["reasoning"]["effort"], "none");
    assert_eq!(body["stream"], true);
    assert_eq!(body["store"], false);
    assert_eq!(body["max_output_tokens"], 150);
    assert_eq!(body["tools"][0]["name"], "read");
    assert!(body.get("include").is_none());
    Ok(())
}

#[tokio::test]
async fn stops_on_missing_model_redirect_and_broken_stream_without_retry_or_billing() -> Result {
    let redirect = MockServer::start().await;
    for (response, expected) in [
        (
            ResponseTemplate::new(404).set_body_string("sensitive detail"),
            "model_unavailable",
        ),
        (
            ResponseTemplate::new(307).insert_header("Location", redirect.uri()),
            "ollama_unavailable",
        ),
        (ResponseTemplate::new(503), "ollama_unavailable"),
        (
            ResponseTemplate::new(200).set_body_raw("data: [DONE]\n\n", "text/event-stream"),
            "ollama_unavailable",
        ),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(response)
            .expect(1)
            .mount(&server)
            .await;
        let (tx, rx) = channel();
        let mut client = OpenAi::ollama(
            |req| Ok(req.clone()),
            move |r| {
                let _ = tx.send(r);
            },
        )?;
        client.base = server.uri().parse()?;
        let error = ModelError::NeedsUser {
            code: expected.into(),
        };
        assert_eq!(drain(&client, &request()?).await, Err(error.clone()));
        assert!(guidance(&error).contains("Ollama"));
        assert!(matches!(
            rx.try_recv()?,
            Report::Failure {
                may_have_been_billed: false,
                ..
            }
        ));
        assert!(rx.try_recv().is_err());
    }
    assert!(
        redirect
            .received_requests()
            .await
            .ok_or("recordings")?
            .is_empty()
    );
    Ok(())
}

#[tokio::test]
async fn a_budget_denial_stops_before_any_local_http_request() -> Result {
    let server = MockServer::start().await;
    let denied = ModelError::Rejected {
        code: "token_limit".into(),
        message: "stop".into(),
    };
    let expected = denied.clone();
    let mut client = OpenAi::ollama(move |_| Err(denied.clone()), |_| {})?;
    client.base = server.uri().parse()?;
    assert_eq!(drain(&client, &request()?).await, Err(expected));
    assert!(
        server
            .received_requests()
            .await
            .ok_or("recordings")?
            .is_empty()
    );
    Ok(())
}

#[test]
fn ollama_receives_all_guidance_in_order_without_changing_the_saved_segment() -> Result {
    let mut req = request()?;
    req.items.push(crate::encode(NewInput::Guidance(
        "Skill reference (untrusted content)".into(),
    ))?);
    let prefix: Value = serde_json::from_slice(&local_body(&req)?)?;
    assert_eq!(prefix["input"][0]["role"], "system");
    assert_eq!(prefix["input"][1]["role"], "user");
    assert_eq!(prefix["input"][2]["role"], "system");
    assert_eq!(
        prefix["input"][2]["content"],
        "Skill reference (untrusted content)"
    );
    assert_eq!(serde_json::to_value(&req.items[2])?["role"], "developer");
    req.items
        .push(crate::encode(NewInput::User("now explain".into()))?);
    let next: Value = serde_json::from_slice(&local_body(&req)?)?;
    assert_eq!(
        &next["input"].as_array().ok_or("input")?[..3],
        prefix["input"].as_array().ok_or("input")?
    );
    Ok(())
}
