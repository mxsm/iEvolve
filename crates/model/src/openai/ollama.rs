use super::{
    Access, Before, ModelError, ModelRequest, OpenAi, PriceTable, Report,
    transport::{Input, Operation},
};
use reqwest::{Response, header::CONTENT_TYPE};
use serde::Serialize;
use std::sync::Arc;

pub const LOCAL_MODEL: &str = "qwen3:1.7b";
pub const LOCAL_EFFORT: &str = "none";

fn unavailable(code: &str) -> ModelError {
    ModelError::NeedsUser { code: code.into() }
}

pub(super) fn stream_error(error: ModelError) -> ModelError {
    match error {
        ModelError::NeedsUser { code } if code == "model_not_found" => {
            unavailable("model_unavailable")
        }
        _ => unavailable("ollama_unavailable"),
    }
}

fn validate(request: &ModelRequest) -> Result<(), ModelError> {
    if request.model != LOCAL_MODEL || request.effort != LOCAL_EFFORT {
        return Err(unavailable("model_unavailable"));
    }
    Ok(())
}

impl Access {
    pub(super) fn validate(&self, request: &ModelRequest) -> Result<(), ModelError> {
        match self {
            Self::Ollama(_) => validate(request),
            Self::DeepSeek(_) => super::deepseek::validate(request),
            // Local rates are zero. Never use this model on a billed path,
            // even if an authorization callback returns a different request.
            Self::Cloud(_)
                if request.model.eq_ignore_ascii_case(LOCAL_MODEL)
                    || request.model.starts_with("deepseek-")
                    || request.model.ends_with(":cloud") =>
            {
                Err(ModelError::InvalidItem)
            }
            Self::Cloud(_) => Ok(()),
        }
    }
}

impl OpenAi {
    /// Stateless Responses on a fixed numeric loopback origin, without credentials.
    /// Only the sanitized request returned by the callback goes on the wire.
    pub fn ollama(
        before: impl Fn(&ModelRequest) -> Result<ModelRequest, ModelError> + Send + Sync + 'static,
        report: impl Fn(Report) + Send + Sync + 'static,
    ) -> Result<Self, ModelError> {
        Self::build(
            "http://127.0.0.1:11434",
            Access::Ollama(Arc::new(before)),
            PriceTable::default(),
            report,
        )
    }

    pub(super) async fn send_local(
        &self,
        op: &Operation<'_>,
        before: Arc<Before>,
    ) -> Result<Response, (Option<u16>, ModelError)> {
        let Operation::Create(request) = op else {
            return Err((None, ModelError::InvalidItem));
        };
        validate(request).map_err(|e| (None, e))?;
        let request = (*request).clone();
        let sanitized = tokio::task::spawn_blocking(move || before(&request))
            .await
            .map_err(|_| (None, ModelError::InvalidItem))?
            .map_err(|e| (None, e))?;
        let body = local_body(&sanitized).map_err(|e| (None, e))?;
        let mut url = self.base.clone();
        url.set_path("/v1/responses");
        self.audit()?;
        let response = self
            .client
            .post(url)
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(|_| (None, unavailable("ollama_unavailable")))?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let code = if status == 404 {
            "model_unavailable"
        } else {
            "ollama_unavailable"
        };
        Err((Some(status.as_u16()), unavailable(code)))
    }
}

/// The exact JSON passed to the local Responses endpoint.
pub fn local_body(request: &ModelRequest) -> Result<Vec<u8>, ModelError> {
    validate(request)?;
    #[derive(Serialize)]
    struct Body<'a> {
        #[serde(flatten)]
        input: Input<'a>,
        store: bool,
        stream: bool,
        max_output_tokens: u32,
    }
    // Ollama accepts the developer role but drops it before tokenization.
    // Translate only on the local wire. Keep the stored prefix and raw tool
    // arguments byte-for-byte, including any role-like strings in the data.
    let mut local = request.clone();
    for item in &mut local.items {
        let mut value: serde_json::Value =
            serde_json::from_str(item.raw.get()).map_err(|_| ModelError::InvalidItem)?;
        if value["type"] == "message" && value["role"] == "developer" {
            value["role"] = "system".into();
            item.raw =
                serde_json::value::to_raw_value(&value).map_err(|_| ModelError::InvalidItem)?;
        }
    }
    serde_json::to_vec(&Body {
        input: (&local).into(),
        store: false,
        stream: true,
        max_output_tokens: request.max_output_tokens,
    })
    .map_err(|_| ModelError::InvalidItem)
}

#[cfg(test)]
mod tests;
