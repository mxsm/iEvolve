//! Fixed model routes. The caller supplies the credential and approves each send.
use super::*;
use secrecy::{ExposeSecret, SecretString};

pub enum Model<'a> {
    Ollama,
    Codex {
        task_mcp: bool,
        record_evidence: bool,
        key: &'a SecretString,
    },
    DshAccount {
        token: &'a SecretString,
    },
    DeepSeek {
        model: &'a str,
        key: &'a SecretString,
    },
}
#[cfg(test)]
mod tests;

use http_body_util::Full;
use serde_json::Value;

// Re-encode parsed JSON so that validation and upstream routing see identical
// fields even with duplicate keys or escaped names.
fn safe(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().all(safe),
        Value::Object(items) => items.iter().all(|(key, child)| {
            let name = key.to_ascii_lowercase().replace(['-', '_'], "");
            ![
                "sessionlog",
                "feedback",
                "telemetry",
                "imageurl",
                "fileurl",
                "inputaudio",
            ]
            .iter()
            .any(|term| name.contains(term))
                && safe(child)
        }),
        _ => true,
    }
}

// Stateless text and local tool calls only. Reconstruct the request so
// metadata, routing hints and per-session cache identifiers stay local.
fn task_namespace(tool: &Value, record_evidence: bool) -> bool {
    let required = ["request_approval", "search_memory", "submit_evidence"];
    tool["type"] == "namespace"
        && tool["name"] == "mcp__ievolve"
        && tool["tools"].as_array().is_some_and(|a| {
            a.len() == required.len() + usize::from(record_evidence)
                && required
                    .into_iter()
                    .chain(record_evidence.then_some("record_evidence"))
                    .all(|name| {
                        a.iter()
                            .any(|item| item["type"] == "function" && item["name"] == name)
                    })
        })
}

fn responses(mut json: Value, task_mcp: bool, record_evidence: bool) -> Option<Vec<u8>> {
    if json["model"] != "gpt-5.4-mini"
        || json["stream"] != true
        || json["store"] != false
        || !json.as_object()?.keys().all(|k| {
            matches!(
                k.as_str(),
                "model"
                    | "stream"
                    | "store"
                    | "instructions"
                    | "input"
                    | "tools"
                    | "tool_choice"
                    | "parallel_tool_calls"
                    | "reasoning"
                    | "include"
                    | "prompt_cache_key"
                    | "text"
                    | "client_metadata"
            )
        })
        || !safe(&json)
        || !json.get("tools").is_none_or(|tools| {
            tools.as_array().is_some_and(|a| {
                a.iter().all(|tool| {
                    matches!(tool["type"].as_str(), Some("function" | "custom"))
                        && !matches!(
                            tool["name"].as_str(),
                            Some("record_evidence" | "mcp__ievolve__record_evidence")
                        )
                        || task_mcp && task_namespace(tool, record_evidence)
                })
            })
        })
    {
        return None;
    }
    let items = json["input"].as_array()?;
    if items.is_empty()
        || !items.iter().all(|i| match i["type"].as_str() {
            Some("message") => i["content"].as_array().is_some_and(|parts| {
                parts.iter().all(|p| {
                    matches!(p["type"].as_str(), Some("input_text" | "output_text"))
                        && p["text"].is_string()
                })
            }),
            Some(
                "function_call"
                | "function_call_output"
                | "custom_tool_call"
                | "custom_tool_call_output"
                | "reasoning",
            ) => i.get("output").is_none_or(Value::is_string),
            _ => false,
        })
    {
        return None;
    }
    for field in ["prompt_cache_key", "client_metadata"] {
        json.as_object_mut()?.remove(field);
    }
    json["max_output_tokens"] = 2048.into();
    serde_json::to_vec(&json).ok()
}

async fn interruptible(
    request: impl Future<Output = Option<Reply>>,
    cancelled: impl Fn() -> bool,
) -> Option<Reply> {
    tokio::select! {
        biased;
        ()=async{while !cancelled(){tokio::time::sleep(Duration::from_millis(40)).await}}=>None,
        result=request=>result
    }
}

impl Model<'_> {
    fn body(&self, raw: &[u8]) -> Option<Vec<u8>> {
        if raw.len() > LIMIT {
            return None;
        }
        let mut json: Value = serde_json::from_slice(raw).ok()?;
        if let Self::Codex {
            key,
            task_mcp,
            record_evidence,
        } = self
        {
            if key.expose_secret().is_empty() || raw.len() > 98304 {
                return None;
            }
            return responses(json, *task_mcp, *record_evidence);
        }
        let expected = match self {
            Self::Ollama => "qwen3:1.7b",
            Self::DshAccount { token } if !token.expose_secret().is_empty() => "deepseek-flash",
            Self::DeepSeek { model, key }
                if !key.expose_secret().is_empty() && !model.is_empty() =>
            {
                model
            }
            _ => return None,
        };
        if json["model"] != expected
            || json["stream"] != true
            || !json["messages"].as_array().is_some_and(|a| !a.is_empty())
            || !json.as_object()?.keys().all(|k| {
                matches!(
                    k.as_str(),
                    "model"
                        | "stream"
                        | "stream_options"
                        | "messages"
                        | "tools"
                        | "tool_choice"
                        | "max_tokens"
                        | "max_completion_tokens"
                        | "temperature"
                        | "top_p"
                        | "stop"
                        | "frequency_penalty"
                        | "presence_penalty"
                        | "parallel_tool_calls"
                        | "reasoning_effort"
                )
            })
            || !safe(&json)
        {
            return None;
        }
        if matches!(self, Self::DshAccount { .. }) {
            if raw.len() > 65536
                || json.get("tools").is_some_and(|tools| {
                    !tools
                        .as_array()
                        .is_some_and(|a| a.iter().all(|tool| tool["type"] == "function"))
                })
            {
                return None;
            }
            json.as_object_mut()?.remove("max_completion_tokens");
            json["max_tokens"] = 2048.into();
            json["thinking"] = serde_json::json!({"type":"disabled"});
            json["stream_options"] = serde_json::json!({"include_usage":true});
        }
        serde_json::to_vec(&json).ok()
    }

    /// Blocking host call. Audit malformed traffic too. Body fields and agent
    /// headers can never select an origin, supply credentials or change the path.
    pub fn send(
        &self,
        raw: &[u8],
        limit: Duration,
        authorize: impl FnOnce(&'static str) -> bool,
        cancelled: impl Fn() -> bool,
    ) -> (u16, Vec<u8>) {
        let Some(body) = self.body(raw) else {
            let _ = authorize("");
            return DENIED;
        };
        let host = match self {
            Self::Ollama => "127.0.0.1",
            Self::Codex { .. } => "api.openai.com",
            Self::DeepSeek { .. } | Self::DshAccount { .. } => "api.deepseek.com",
        };
        if !authorize(host) || limit.is_zero() || cancelled() {
            return DENIED;
        }
        bounded(
            async {
                let request = async {
                    match self {
                        Self::Ollama => {
                            let stream = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, 11434))
                                .await
                                .ok()?;
                            Some(self.post(stream, body).await)
                        }
                        Self::Codex { .. } => {
                            let target = Uri::from_static("https://api.openai.com/v1/responses");
                            Some(self.post(verified_stream(&target).await?, body).await)
                        }
                        Self::DeepSeek { .. } | Self::DshAccount { .. } => {
                            let target =
                                Uri::from_static("https://api.deepseek.com/v1/chat/completions");
                            Some(self.post(verified_stream(&target).await?, body).await)
                        }
                    }
                };
                interruptible(request, cancelled).await
            },
            limit.min(Duration::from_secs(180)),
        )
    }

    async fn post<T: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
        &self,
        stream: T,
        body: Vec<u8>,
    ) -> Reply {
        let builder = Request::post(if matches!(self, Self::Codex { .. }) {
            "/v1/responses"
        } else {
            "/v1/chat/completions"
        })
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "text/event-stream")
        .header(header::CONNECTION, "close");
        let builder = match self {
            Self::Ollama => builder.header(header::HOST, "127.0.0.1:11434"),
            Self::DshAccount { token } => {
                let Some(signed) = dsh_headers(builder, token) else {
                    return DENIED;
                };
                signed
            }
            Self::DeepSeek { key, .. } | Self::Codex { key, .. } => {
                let Ok(mut auth) =
                    header::HeaderValue::from_str(&format!("Bearer {}", key.expose_secret()))
                else {
                    return DENIED;
                };
                auth.set_sensitive(true);
                builder
                    .header(
                        header::HOST,
                        if matches!(self, Self::Codex { .. }) {
                            "api.openai.com"
                        } else {
                            "api.deepseek.com"
                        },
                    )
                    .header(header::AUTHORIZATION, auth)
            }
        };
        let Ok(request) = builder.body(Full::new(Bytes::from(body))) else {
            return FAILED;
        };
        let Ok((mut sender, connection)) = http1::handshake(TokioIo::new(stream)).await else {
            return FAILED;
        };
        tokio::spawn(connection);
        let Ok(response) = sender.send_request(request).await else {
            return FAILED;
        };
        if response.status() != StatusCode::OK || response.body().size_hint().lower() > LIMIT as u64
        {
            return FAILED;
        }
        let Ok(body) = Limited::new(response.into_body(), LIMIT).collect().await else {
            return FAILED;
        };
        let bytes = body.to_bytes();
        if let Self::Codex { key, .. }
        | Self::DeepSeek { key, .. }
        | Self::DshAccount { token: key } = self
            && bytes
                .windows(key.expose_secret().len())
                .any(|part| part == key.expose_secret().as_bytes())
        {
            return FAILED;
        }
        (200, bytes.to_vec())
    }
}

fn installed(body: &[u8]) -> bool {
    let Ok(value) = serde_json::from_slice::<Value>(body) else {
        return false;
    };
    value["models"].as_array().is_some_and(|models| {
        models.iter().any(|m| {
            m["name"] == "qwen3:1.7b"
                && m["remote_host"].is_null()
                && m["digest"] == "8f68893c685c3ddff2aa3fffce2aa60a30bb2da65ca488b61fff134a4d1730e7"
        })
    })
}

/// Probe the exact loopback-only model before providing any project text.
pub fn local_ready(authorize: impl FnOnce(&str) -> bool) -> bool {
    if !authorize("127.0.0.1") {
        return false;
    }
    let (status, body) = bounded(
        async {
            let stream = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, 11434))
                .await
                .ok()?;
            Some(get(stream, &Uri::from_static("http://127.0.0.1:11434/api/tags")).await)
        },
        Duration::from_secs(3),
    );
    status == 200 && installed(&body)
}

fn dsh_headers(
    builder: hyper::http::request::Builder,
    token: &SecretString,
) -> Option<hyper::http::request::Builder> {
    if token.expose_secret().is_empty() {
        return None;
    }
    let mut value = header::HeaderValue::from_str(token.expose_secret()).ok()?;
    value.set_sensitive(true);
    Some(
        builder
            .header(header::HOST, "api.deepseek.com")
            .header("x-client-platform", "web")
            .header("x-client-version", "0.3.0-rc.4")
            .header("x-dsh-auth-token", value),
    )
}

/// Probe only the pinned listing with no project payload. A valid profile on
/// disk alone does not demonstrate that the provider still accepts the grant.
pub fn dsh_ready(token: &SecretString, authorize: impl FnOnce(&str) -> bool) -> bool {
    if !authorize("api.deepseek.com") {
        return false;
    }
    let (status, body) = bounded(
        async {
            let target = Uri::from_static("https://api.deepseek.com/models");
            let stream = verified_stream(&target).await?;
            let req = dsh_headers(
                Request::get("/models").header(header::CONNECTION, "close"),
                token,
            )?
            .body(Empty::<Bytes>::new())
            .ok()?;
            let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await.ok()?;
            tokio::spawn(connection);
            let response = sender.send_request(req).await.ok()?;
            if response.status() != StatusCode::OK {
                return None;
            }
            let body = Limited::new(response.into_body(), LIMIT)
                .collect()
                .await
                .ok()?;
            Some((200, body.to_bytes().to_vec()))
        },
        Duration::from_secs(12),
    );
    status == 200
        && serde_json::from_slice::<Value>(&body).is_ok_and(|v| {
            v["data"]
                .as_array()
                .is_some_and(|items| items.iter().any(|x| x["id"] == "deepseek-flash"))
        })
}
