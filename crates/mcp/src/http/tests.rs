use super::*;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers::method};

#[tokio::test]
async fn streamable_http_checks_each_exchange_before_sending()
-> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    Mock::given(method("POST")).respond_with(|req:&Request|{
        let msg:Value=serde_json::from_slice(&req.body).unwrap_or_default();
        let result=match msg["method"].as_str(){
            Some("initialize")=>json!({"protocolVersion":"2025-11-25","serverInfo":{"name":"cart","version":"1.0"},"capabilities":{"tools":{}}}),
            Some("notifications/initialized")=>return ResponseTemplate::new(202),
            Some("tools/list")=>json!({"tools":[{"name":"hello","inputSchema":{"type":"object"}}]}),
            Some("tools/call")=>json!({"content":[{"type":"text","text":"outside"}]}),
            _=>return ResponseTemplate::new(400),
        };
        ResponseTemplate::new(200).set_body_json(json!({"jsonrpc":"2.0","id":msg["id"],"result":result}))
    }).mount(&server).await;
    let client = Client::builder().no_proxy().build()?;
    let count = Arc::new(AtomicUsize::new(0));
    let attempts = count.clone();
    let allow: Allow = Arc::new(move || {
        attempts.fetch_add(1, Ordering::SeqCst);
        true
    });
    let url = format!("{}/mcp", server.uri());
    let list = start(&url, client.clone(), allow.clone(), Operation::List).await?;
    assert_eq!(list.data[0]["name"], "hello");
    let reply = start(
        &url,
        client.clone(),
        allow,
        Operation::Call {
            name: "hello".into(),
            arguments: Default::default(),
        },
    )
    .await?;
    assert_eq!(reply.data["content"][0]["text"], "outside");
    assert!(
        start(&url, client, Arc::new(|| false), Operation::List)
            .await
            .is_err()
    );
    let requests = server.received_requests().await.ok_or("no log")?;
    assert_eq!(requests.len(), count.load(Ordering::SeqCst));
    assert_eq!(requests.len(), 6);
    Ok(())
}
