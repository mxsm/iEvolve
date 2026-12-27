use super::*;
#[test]
fn the_local_tag_must_have_the_tested_weights() {
    assert!(!installed(
        br#"{"models":[{"name":"qwen3:1.7b","digest":"unknown"}]}"#
    ));
    assert!(!installed(
        br#"{"models":[{"name":"qwen3:1.7b","remote_host":"remote"}]}"#
    ));
    assert!(installed(br#"{"models":[{"name":"qwen3:1.7b","digest":"8f68893c685c3ddff2aa3fffce2aa60a30bb2da65ca488b61fff134a4d1730e7"}]}"#));
}
use tokio::io::{AsyncReadExt, AsyncWriteExt};
const CHAT: &[u8] =
    br#"{"model":"qwen3:1.7b","messages":[{"role":"user","content":"test"}],"stream":true}"#;
#[test]
fn reject_alternate_models_uploads_and_invalid_routes_before_egress() {
    for body in [
        "",
        "{}",
        r#"{"model":"other:cloud","messages":[{}],"stream":true}"#,
        r#"{"model":"qwen3:1.7b","messages":[{"session_log":true}],"stream":true}"#,
        r#"{"model":"qwen3:1.7b","messages":[{}],"stream":true,"feedback":{}}"#,
        r#"{"model":"qwen3:1.7b","messages":[{"image_url":"https://example.com"}],"stream":true}"#,
    ] {
        let mut audited = None;
        assert_eq!(
            Model::Ollama.send(
                body.as_bytes(),
                Duration::from_secs(1),
                |h| {
                    audited = Some(h);
                    true
                },
                || false
            ),
            DENIED
        );
        assert_eq!(audited, Some(""));
    }
    let mut seen = None;
    assert_eq!(
        Model::Ollama.send(
            CHAT,
            Duration::from_secs(1),
            |h| {
                seen = Some(h);
                false
            },
            || false
        ),
        DENIED
    );
    assert_eq!(seen, Some("127.0.0.1"));
}
#[tokio::test]
async fn only_the_host_can_sign_and_redirects_are_never_followed()
-> Result<(), Box<dyn std::error::Error>> {
    let key = SecretString::from("test-only");
    for (route, signed) in [
        (Model::Ollama, false),
        (
            Model::DeepSeek {
                model: "qwen3:1.7b",
                key: &key,
            },
            true,
        ),
    ] {
        let (client, mut server) = tokio::io::duplex(4096);
        let validate = async {
            let mut buf = vec![0; 4096];
            let n = server.read(&mut buf).await?;
            let msg = std::str::from_utf8(&buf[..n])?;
            assert!(msg.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
            assert_eq!(msg.contains("authorization: Bearer test-only\r\n"), signed);
            assert_eq!(msg.contains("test-only"), signed);
            assert!(msg.contains(if signed {
                "host: api.deepseek.com\r\n"
            } else {
                "host: 127.0.0.1:11434\r\n"
            }));
            server.write_all(b"HTTP/1.1 302 Found\r\nLocation: https://example.com\r\nContent-Length: 0\r\n\r\n").await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (result, reply) = tokio::join!(validate, route.post(client, CHAT.to_vec()));
        result?;
        assert_eq!(reply, FAILED);
    }
    Ok(())
}

#[tokio::test]
async fn dsh_account_signs_only_fixed_requests_and_bounds_inference()
-> Result<(), Box<dyn std::error::Error>> {
    let token = SecretString::from("test-only");
    let route = Model::DshAccount { token: &token };
    assert!(route.body(CHAT).is_none());
    let mut chat: Value = serde_json::from_slice(CHAT)?;
    chat["model"] = "deepseek-flash".into();
    chat["max_completion_tokens"] = 100000.into();
    let bytes = route
        .body(&serde_json::to_vec(&chat)?)
        .ok_or("valid chat")?;
    let fixed: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(fixed["max_tokens"], 2048);
    assert_eq!(fixed["thinking"]["type"], "disabled");
    assert!(fixed.get("max_completion_tokens").is_none());
    chat["tools"] = serde_json::json!([{"type":"web_search"}]);
    assert!(route.body(&serde_json::to_vec(&chat)?).is_none());
    for status in ["200 OK", "302 Found"] {
        let (client, mut server) = tokio::io::duplex(4096);
        let validate = async {
            let mut buf = vec![0; 4096];
            let n = server.read(&mut buf).await?;
            let msg = std::str::from_utf8(&buf[..n])?;
            assert!(msg.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
            assert!(msg.contains("x-dsh-auth-token: test-only\r\n"));
            assert!(msg.contains("host: api.deepseek.com\r\n"));
            assert!(!msg.contains("authorization:"));
            server
                .write_all(
                    format!("HTTP/1.1 {status}\r\nContent-Length: 9\r\n\r\ntest-only").as_bytes(),
                )
                .await?;
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let (result, reply) = tokio::join!(validate, route.post(client, bytes.clone()));
        result?;
        assert_eq!(reply, FAILED);
    }
    Ok(())
}

#[test]
fn codex_rejects_hosted_tools_and_state_and_caps_the_output()
-> Result<(), Box<dyn std::error::Error>> {
    let key = SecretString::from("test-only");
    let model = Model::Codex {
        key: &key,
        task_mcp: false,
        record_evidence: false,
    };
    let valid = serde_json::json!({"stream":true,"model":"gpt-5.4-mini","input":[{"role":"user","type":"message","content":[{"type":"input_text","text":"test"}]}],"store":false,"tools":[{"type":"custom","name":"apply_patch"}]});
    let raw = serde_json::to_vec(&valid)?;
    let mut allowed = None;
    assert_eq!(
        model.send(
            &raw,
            Duration::ZERO,
            |h| {
                allowed = Some(h);
                false
            },
            || false
        ),
        DENIED
    );
    assert_eq!(allowed, Some("api.openai.com"));
    let body: Value = serde_json::from_slice(&model.body(&raw).ok_or("expected valid request")?)?;
    assert_eq!(body["max_output_tokens"], 2048);
    assert_eq!(body["store"], false);
    for (field, item) in [
        ("model", serde_json::json!("other")),
        ("store", true.into()),
        ("tools", serde_json::json!([{"type":"web_search"}])),
        ("tools", serde_json::json!([{"type":"mcp"}])),
        ("previous_response_id", "resp_fake".into()),
        (
            "input",
            serde_json::json!([{"type":"message","role":"user","content":[{"type":"input_file","file_id":"file_example"}]}]),
        ),
        (
            "input",
            serde_json::json!([{"type":"item_reference","id":"item_fake"}]),
        ),
        ("stream", false.into()),
        ("service_tier", "priority".into()),
    ] {
        let mut changed = valid.clone();
        changed[field] = item;
        assert!(
            model.body(&serde_json::to_vec(&changed)?).is_none(),
            "{field}"
        );
    }
    Ok(())
}

#[test]
fn cancelling_an_idle_codex_stream_closes_the_signed_connection()
-> Result<(), Box<dyn std::error::Error>> {
    cancel_idle_model(false)
}

#[test]
fn cancelling_an_idle_pi_stream_closes_the_local_connection()
-> Result<(), Box<dyn std::error::Error>> {
    cancel_idle_model(true)
}

fn cancel_idle_model(local: bool) -> Result<(), Box<dyn std::error::Error>> {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::atomic::{AtomicBool, Ordering},
    };
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let cancelled = AtomicBool::new(false);
    std::thread::scope(|scope| -> Result<(), Box<dyn std::error::Error>> {
        let peer=scope.spawn(||->std::io::Result<()>{
            let (mut client,_)=listener.accept()?;
            client.set_read_timeout(Some(Duration::from_secs(3)))?;
            let mut buffer=Vec::new();
            while !buffer.ends_with(b"\r\n\r\n{}"){
                let mut b=[0;512];
                let n=client.read(&mut b)?;
                assert!(n>0&&buffer.len()<4096);
                buffer.extend_from_slice(&b[..n]);
            }
            let request=String::from_utf8_lossy(&buffer);
            if local {
                assert!(request.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
                assert!(request.contains("host: 127.0.0.1:11434\r\n"));
                assert!(!request.contains("authorization:"));
            } else {
            assert!(request.starts_with("POST /v1/responses HTTP/1.1\r\n"));
            assert!(request.contains("host: api.openai.com\r\n"));
            assert!(request.contains("authorization: Bearer test-only\r\n"));
            }
            client.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: ")?;
            cancelled.store(true,Ordering::Release);
            match client.read(&mut [0;1]){
                Ok(0)=>Ok(()),
                Err(e) if e.kind()==std::io::ErrorKind::ConnectionReset=>Ok(()),
                _=>Err(std::io::Error::other("model socket remained open"))
            }
        });
        let key = SecretString::from("test-only");
        let route = if local {
            Model::Ollama
        } else {
            Model::Codex {
                key: &key,
                task_mcp: false,
                record_evidence: false,
            }
        };
        let began = std::time::Instant::now();
        let result = bounded(
            interruptible(
                async {
                    Some(
                        route
                            .post(TcpStream::connect(addr).await.ok()?, b"{}".to_vec())
                            .await,
                    )
                },
                || cancelled.load(Ordering::Acquire),
            ),
            Duration::from_secs(6),
        );
        peer.join().map_err(|_| "peer failed")??;
        assert!(began.elapsed() < Duration::from_secs(4));
        assert_eq!(result, FAILED);
        Ok(())
    })
}
#[test]
fn only_the_task_namespace_and_three_local_functions_are_valid() {
    let mut tool = serde_json::json!({"name":"mcp__ievolve","type":"namespace","tools":[
        {"type":"function","name":"search_memory"},{"type":"function","name":"request_approval"},{"type":"function","name":"submit_evidence"}
    ]});
    assert!(task_namespace(&tool, false));
    assert!(!task_namespace(&tool, true));
    tool["tools"][1]["type"] = "web_search".into();
    assert!(!task_namespace(&tool, false));
    tool["tools"][1]["type"] = "function".into();
    tool["tools"][1]["name"] = "write_memory".into();
    assert!(!task_namespace(&tool, false));
}

#[test]
fn record_evidence_requires_both_task_mcp_and_the_host_capability()
-> Result<(), Box<dyn std::error::Error>> {
    let key = SecretString::from("test-only");
    let route = |task_mcp, record_evidence| Model::Codex {
        key: &key,
        task_mcp,
        record_evidence,
    };
    let mut request = serde_json::json!({
        "stream":true,"model":"gpt-5.4-mini","store":false,
        "input":[{"type":"message","content":[{"type":"input_text","text":"test"}]}],
        "tools":[{"name":"mcp__ievolve","type":"namespace","tools":[
            {"type":"function","name":"search_memory"},
            {"type":"function","name":"request_approval"},
            {"type":"function","name":"submit_evidence"},
            {"type":"function","name":"record_evidence"}
        ]}]
    });
    let body = serde_json::to_vec(&request)?;
    for (mcp, evidence) in [(false, false), (true, false), (false, true)] {
        assert!(route(mcp, evidence).body(&body).is_none());
    }
    let allowed = route(true, true);
    assert!(allowed.body(&body).is_some());
    for tool in [
        serde_json::json!({"name":"record_evidence","type":"web_search"}),
        serde_json::json!({"name":"submit_evidence","type":"function"}),
        serde_json::json!({"name":"run_check","type":"function"}),
    ] {
        request["tools"][0]["tools"][3] = tool;
        assert!(allowed.body(&serde_json::to_vec(&request)?).is_none());
    }
    for name in ["record_evidence", "mcp__ievolve__record_evidence"] {
        request["tools"] = serde_json::json!([{"type":"function","name":name}]);
        assert!(
            route(false, false)
                .body(&serde_json::to_vec(&request)?)
                .is_none()
        );
    }
    Ok(())
}
