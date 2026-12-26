use ievolve_core::*;
use ievolve_model::{encode, openai::*};
use serde_json::{Value, json};
use std::{
    sync::mpsc::{Receiver, channel},
    time::Duration,
};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const COMPLETE: &str = "data: {\"type\":\"response.completed\",\"response\":{\"output\":[{ \"type\":\"message\", \"content\":[], \"z\":1.00 }],\"usage\":{\"input_tokens\":100,\"input_tokens_details\":{\"cached_tokens\":20},\"output_tokens\":10,\"output_tokens_details\":{\"reasoning_tokens\":3}}}}\n\n";
const PARTIAL: &str = "data: {\"type\":\"response.output_text.delta\",\"delta\":\"partial\"}\n\ndata: {\"type\":\"response.output_item.done\",\"item\":{\"type\":\"function_call\",\"name\":\"never\",\"call_id\":\"c\",\"arguments\":\"{}\"}}\n\n";
fn authorize(request: Option<ModelRequest>) -> std::result::Result<Authorized, ModelError> {
    Ok(Authorized {
        key: "fake-local-only".into(),
        request,
    })
}
fn provider(server: &MockServer) -> Result<(OpenAi, Receiver<Report>)> {
    let (tx, rx) = channel();
    let client = OpenAi::new(&server.uri(), authorize, PriceTable::default(), move |r| {
        let _ = tx.send(r);
    })?;
    Ok((client, rx))
}
fn request() -> Result<ModelRequest> {
    let reasoning = r#"{ "type":"reasoning", "encrypted_content":"[redacted]", "n":1.00 }"#;
    let tool = r#"{"type":"function","name":"read","strict":true,"parameters":{"type":"object","properties":{},"additionalProperties":false}}"#;
    Ok(ModelRequest {
        // This fixture exercises the Sol rate card independently of the default.
        model: "gpt-6.2-sol".into(),
        effort: DEFAULT_EFFORT.into(),
        items: vec![
            encode(NewInput::Guidance("guide".into()))?,
            encode(NewInput::User("hello".into()))?,
            serde_json::from_str(reasoning)?,
        ],
        tools: vec![serde_json::from_str(tool)?].into(),
        max_output_tokens: 100,
    })
}
fn sse(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body, "text/event-stream")
}
async fn reply(server: &MockServer, response: ResponseTemplate, n: u64) {
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(response)
        .up_to_n_times(n)
        .expect(n)
        .mount(server)
        .await;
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
#[tokio::test]
async fn sends_full_history_preserves_raw_items_and_accounts_for_usage() -> Result {
    let server = MockServer::start().await;
    let (c, rx) = provider(&server)?;
    let req = request()?;
    reply(&server, sse(COMPLETE), 1).await;
    let events = drain(&c, &req).await?;
    let [
        ModelEvent::Item(item),
        ModelEvent::Finished {
            stop: Stop::Complete,
            ..
        },
    ] = events.as_slice()
    else {
        panic!("unexpected events")
    };
    assert_eq!(
        item.raw.get(),
        r#"{ "type":"message", "content":[], "z":1.00 }"#
    );
    assert!(matches!(
        rx.try_recv()?,
        Report::Usage {
            usd_micros: 262,
            usage: Usage {
                cached: 20,
                reasoning: 3,
                ..
            },
            ..
        }
    ));
    let requests = server
        .received_requests()
        .await
        .ok_or("mock recordings disabled")?;
    let bytes = std::str::from_utf8(&requests[0].body)?;
    assert!(bytes.contains(req.items[2].raw.get()));
    let body: Value = serde_json::from_str(bytes)?;
    assert_eq!(body["store"], false);
    assert_eq!(body["stream"], true);
    assert_eq!(body["input"][0]["role"], "developer");
    assert_eq!(body["input"][1]["content"], "hello");
    assert!(body.get("instructions").is_none());
    assert_eq!(body["reasoning"]["effort"], "medium");
    assert_eq!(body["include"][0], "reasoning.encrypted_content");
    assert_eq!(body["tools"][0]["strict"], true);
    assert_eq!(
        requests[0].headers["authorization"],
        "Bearer fake-local-only"
    );
    Ok(())
}
#[tokio::test]
async fn metadata_calls_are_scoped_to_the_configured_origin() -> Result {
    let server = MockServer::start().await;
    let (c, _) = provider(&server)?;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data":[{"id":"mock"}]})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/responses/input_tokens"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"input_tokens":42})))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(c.list_models().await?, ["mock"]);
    assert_eq!(c.count_tokens(&request()?).await?, 42);
    let other = MockServer::start().await;
    reply(
        &server,
        ResponseTemplate::new(307).insert_header("Location", other.uri()),
        1,
    )
    .await;
    assert!(drain(&c, &request()?).await.is_err());
    assert_eq!(
        other
            .received_requests()
            .await
            .ok_or("missing requests")?
            .len(),
        0
    );
    for bad in [
        "http://example.org",
        "https://user@localhost",
        "https://localhost/?query",
        "https://localhost/#frag",
        "file:///fake",
    ] {
        assert!(OpenAi::new(bad, authorize, PriceTable::default(), |_| {}).is_err());
    }
    Ok(())
}
#[tokio::test]
async fn retries_transient_errors_only() -> Result {
    for status in [429, 500, 503] {
        let server = MockServer::start().await;
        let (c, rx) = provider(&server)?;
        reply(
            &server,
            ResponseTemplate::new(status).insert_header("retry-after-ms", "1"),
            1,
        )
        .await;
        reply(&server, sse(COMPLETE), 1).await;
        drain(&c, &request()?).await?;
        assert!(
            rx.try_iter()
                .any(|r| matches!(r,Report::Retry{delay,..} if delay==Duration::from_millis(1)))
        );
    }
    for (status, code) in [
        (400, "bad_request"),
        (401, "invalid_api_key"),
        (403, "unsupported_country_region_territory"),
        (404, "model_not_found"),
        (429, "credit_balance_exhausted"),
        (429, "project_spend_limit_exceeded"),
    ] {
        let server = MockServer::start().await;
        let (c, rx) = provider(&server)?;
        reply(
            &server,
            ResponseTemplate::new(status)
                .set_body_json(json!({"error":{"code":code,"message":"private body"}})),
            1,
        )
        .await;
        let err = drain(&c, &request()?)
            .await
            .err()
            .ok_or("failure required")?;
        assert!(!format!("{err:?}").contains("private body"));
        assert!(matches!(rx.try_recv()?,Report::Failure{status:Some(s),..} if s==status));
        assert!(!guidance(&err).is_empty());
    }
    Ok(())
}
#[tokio::test]
async fn dropped_stream_cancels_retry_wait() -> Result {
    let server = MockServer::start().await;
    let (c, rx) = provider(&server)?;
    reply(
        &server,
        ResponseTemplate::new(503).insert_header("retry-after", "2"),
        1,
    )
    .await;
    let stream = c.stream(&request()?).await?;
    let delay = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(Report::Retry { delay, .. }) = rx.try_recv() {
                break delay;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    assert_eq!(delay, Duration::from_secs(2));
    drop(stream);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    assert_eq!(server.received_requests().await.ok_or("no log")?.len(), 1);
    Ok(())
}
#[tokio::test]
async fn early_disconnect_never_delivers_a_tool_and_retries_only_twice() -> Result {
    let server = MockServer::start().await;
    let (c, rx) = provider(&server)?;
    reply(&server, sse(PARTIAL), 3).await;
    let mut stream = c.stream(&request()?).await?;
    let mut interrupted = false;
    while let Some(event) = stream.next().await {
        match event {
            Ok(ModelEvent::Text(_) | ModelEvent::Discarded) => {}
            Err(ModelError::Interrupted) => interrupted = true,
            _ => panic!("partial reply escaped"),
        }
    }
    assert!(interrupted);
    let reports: Vec<_> = rx.try_iter().collect();
    assert_eq!(
        reports
            .iter()
            .filter(|r| matches!(
                r,
                Report::Failure {
                    may_have_been_billed: true,
                    ..
                }
            ))
            .count(),
        3
    );
    assert_eq!(
        reports
            .iter()
            .filter(|r| matches!(r, Report::Retry { discard: true, .. }))
            .count(),
        2
    );
    Ok(())
}
#[tokio::test]
async fn a_retry_resets_display_before_the_successful_reply() -> Result {
    let server = MockServer::start().await;
    let (client, _) = provider(&server)?;
    reply(&server, sse(PARTIAL), 1).await;
    reply(&server, sse(COMPLETE), 1).await;
    let events = drain(&client, &request()?).await?;
    assert!(matches!(events.as_slice(), [
        ModelEvent::Text(text),
        ModelEvent::Discarded,
        ModelEvent::Item(_),
        ModelEvent::Finished{stop:Stop::Complete,..}
    ] if text=="partial"));
    Ok(())
}

#[tokio::test]
async fn incomplete_replies_never_commit_tools() -> Result {
    for (reason, stop, n) in [
        ("max_output_tokens", Stop::OutputLimit, 2),
        ("content_filter", Stop::Filtered, 1),
    ] {
        let server = MockServer::start().await;
        let (c, rx) = provider(&server)?;
        let incomplete = json!({"type":"response.incomplete","response":{"incomplete_details":{"reason":reason},"output":[{"type":"function_call"}],"usage":{"input_tokens":1,"output_tokens":2}}});
        reply(&server, sse(&format!("data: {incomplete}\n\n")), n).await;
        let events = drain(&c, &request()?).await?;
        assert!(matches!(events.as_slice(),[ModelEvent::Finished{stop:s,..}] if *s==stop));
        let reports: Vec<_> = rx.try_iter().collect();
        assert_eq!(
            reports
                .iter()
                .filter(|r| matches!(r, Report::Usage { .. }))
                .count() as u64,
            n
        );
        if n == 2 {
            let calls = server.received_requests().await.ok_or("missing calls")?;
            assert_eq!(
                serde_json::from_slice::<Value>(&calls[1].body)?["max_output_tokens"],
                200
            );
        } else {
            assert!(
                reports
                    .iter()
                    .any(|r| matches!(r,Report::Filtered(s) if s==reason))
            );
        }
    }
    Ok(())
}
