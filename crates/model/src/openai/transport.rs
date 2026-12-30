use super::{Access, Authorized, OpenAi, PriceTable, Report, errors, ollama};
use ievolve_core::{ModelError, ModelRequest};
use reqwest::{
    Client, Response, Url,
    header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue},
};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use std::{net::IpAddr, time::Duration};

fn reject(code: &str) -> ModelError {
    ModelError::Rejected {
        code: code.into(),
        message: "Check the configured provider and request.".into(),
    }
}

#[derive(Serialize)]
struct Reasoning<'a> {
    effort: &'a str,
}

#[derive(Serialize)]
pub(super) struct Input<'a> {
    model: &'a str,
    reasoning: Reasoning<'a>,
    input: &'a [ievolve_core::Item],
    tools: &'a [Box<serde_json::value::RawValue>],
}

impl<'a> From<&'a ModelRequest> for Input<'a> {
    fn from(r: &'a ModelRequest) -> Self {
        Self {
            model: &r.model,
            reasoning: Reasoning { effort: &r.effort },
            input: &r.items,
            tools: &r.tools,
        }
    }
}

pub fn response_body(request: &ModelRequest) -> Result<Vec<u8>, ModelError> {
    #[derive(Serialize)]
    struct Body<'a> {
        #[serde(flatten)]
        input: Input<'a>,
        store: bool,
        stream: bool,
        include: [&'static str; 1],
        max_output_tokens: u32,
    }
    serde_json::to_vec(&Body {
        input: request.into(),
        store: false,
        stream: true,
        include: ["reasoning.encrypted_content"],
        max_output_tokens: request.max_output_tokens,
    })
    .map_err(|_| ModelError::InvalidItem)
}

pub(super) enum Operation<'a> {
    List,
    Search(&'a str),
    Count(&'a ModelRequest),
    Create(&'a ModelRequest),
}

impl OpenAi {
    /// Called after constructing a valid request, immediately before dispatch.
    /// Only expose the destination host. A failed audit prevents transmission.
    pub fn with_audit(
        mut self,
        audit: impl Fn(&str) -> Result<(), ModelError> + Send + Sync + 'static,
    ) -> Self {
        self.audit = Some(std::sync::Arc::new(audit));
        self
    }

    pub(super) fn audit(&self) -> Result<(), (Option<u16>, ModelError)> {
        if let Some(check) = &self.audit {
            let host = self
                .base
                .host_str()
                .ok_or((None, ModelError::InvalidItem))?;
            check(host).map_err(|e| (None, e))?;
        }
        Ok(())
    }

    /// Accept only an origin or its v1 root. Plain HTTP is limited to numeric loopback.
    pub fn new(
        base: &str,
        authorize: impl Fn(Option<ModelRequest>) -> Result<Authorized, ModelError>
        + Send
        + Sync
        + 'static,
        prices: PriceTable,
        report: impl Fn(Report) + Send + Sync + 'static,
    ) -> Result<Self, ModelError> {
        Self::build(
            base,
            Access::Cloud(std::sync::Arc::new(authorize)),
            prices,
            report,
        )
    }

    pub fn deepseek(
        base: &str,
        authorize: impl Fn(Option<ModelRequest>) -> Result<Authorized, ModelError>
        + Send
        + Sync
        + 'static,
        prices: PriceTable,
        report: impl Fn(Report) + Send + Sync + 'static,
    ) -> Result<Self, ModelError> {
        Self::build(
            base,
            Access::DeepSeek(std::sync::Arc::new(authorize)),
            prices,
            report,
        )
    }

    pub(super) fn build(
        base: &str,
        access: Access,
        prices: PriceTable,
        report: impl Fn(Report) + Send + Sync + 'static,
    ) -> Result<Self, ModelError> {
        let mut base = Url::parse(base).map_err(|_| reject("invalid_endpoint"))?;
        let local = base
            .host_str()
            .and_then(|s| s.trim_matches(['[', ']']).parse::<IpAddr>().ok())
            .is_some_and(|ip| ip.is_loopback());
        if !(base.scheme() == "https" || local && base.scheme() == "http")
            || !base.username().is_empty()
            || base.password().is_some()
            || base.query().is_some()
            || base.fragment().is_some()
            || !matches!(base.path(), "/" | "/v1" | "/v1/")
        {
            return Err(reject("invalid_endpoint"));
        }
        if matches!(&access, Access::DeepSeek(_)) {
            if !local && base.as_str() != "https://api.deepseek.com/" {
                return Err(reject("invalid_endpoint"));
            }
            base.set_path("/");
        } else {
            base.set_path("/v1/");
        }
        // reqwest's system-proxy feature handles host proxy discovery. A local
        // test or loopback provider must never travel through a proxy.
        let mut builder = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(90));
        if local {
            builder = builder.no_proxy();
        }
        let client = builder.build().map_err(|_| reject("invalid_transport"))?;
        Ok(Self {
            audit: None,
            client,
            base,
            access,
            prices: prices.into(),
            report: std::sync::Arc::new(report),
        })
    }

    pub async fn list_models(&self) -> Result<Vec<String>, ModelError> {
        #[derive(Deserialize)]
        struct Model {
            id: String,
        }
        #[derive(Deserialize)]
        struct List {
            data: Vec<Model>,
        }
        let data = self.metadata(Operation::List).await?;
        Ok(serde_json::from_slice::<List>(&data)
            .map_err(|_| ModelError::InvalidItem)?
            .data
            .into_iter()
            .map(|m| m.id)
            .collect())
    }

    pub async fn count_tokens(&self, request: &ModelRequest) -> Result<u64, ModelError> {
        #[derive(Deserialize)]
        struct Count {
            input_tokens: u64,
        }
        let data = self.metadata(Operation::Count(request)).await?;
        Ok(serde_json::from_slice::<Count>(&data)
            .map_err(|_| ModelError::InvalidItem)?
            .input_tokens)
    }

    async fn metadata(&self, op: Operation<'_>) -> Result<Vec<u8>, ModelError> {
        let mut retries = 0;
        loop {
            let result = match self.send(&op).await {
                Ok(response) => read_body(response, 4 * 1024 * 1024)
                    .await
                    .map_err(|error| (None, error)),
                Err(failure) => Err(failure),
            };
            match result {
                Ok(data) => return Ok(data),
                Err(failure) => self.retry(failure, &mut retries, false).await?,
            }
        }
    }

    pub(super) async fn send(
        &self,
        op: &Operation<'_>,
    ) -> Result<Response, (Option<u16>, ModelError)> {
        let authorize = match &self.access {
            Access::Cloud(authorize) => authorize.clone(),
            Access::DeepSeek(authorize) if matches!(op, Operation::List | Operation::Create(_)) => {
                authorize.clone()
            }
            Access::DeepSeek(_) => return Err((None, ModelError::InvalidItem)),
            Access::Ollama(before) => return self.send_local(op, before.clone()).await,
        };
        let original = match op {
            Operation::Create(r) | Operation::Count(r) => {
                self.access.validate(r).map_err(|e| (None, e))?;
                Some((*r).clone())
            }
            Operation::List | Operation::Search(_) => None,
        };
        // Credential services may perform blocking IPC. Cancelling this future
        // drops the result before any HTTP request can be started.
        let Authorized { key, request } = tokio::task::spawn_blocking(move || authorize(original))
            .await
            .map_err(|_| (None, reject("authorization_failed")))?
            .map_err(|e| (None, e))?;
        if let Some(request) = &request {
            self.access.validate(request).map_err(|e| (None, e))?;
        }
        let mut url = self.base.clone();
        let (path, body) = match (op, request.as_ref()) {
            (Operation::Create(_), Some(r)) if matches!(&self.access, Access::DeepSeek(_)) => (
                "responses",
                Some(super::deepseek::body(r).map_err(|e| (None, e))?),
            ),
            (Operation::Create(_), Some(r)) => {
                ("responses", Some(response_body(r).map_err(|e| (None, e))?))
            }
            (Operation::Count(_), Some(r)) => (
                "responses/input_tokens",
                Some(
                    serde_json::to_vec(&Input::from(r))
                        .map_err(|_| (None, ModelError::InvalidItem))?,
                ),
            ),
            (Operation::Search(query), None) => (
                "responses",
                Some(super::search::payload(query).to_string().into_bytes()),
            ),
            (Operation::List, None) => ("models", None),
            _ => return Err((None, ModelError::InvalidItem)),
        };
        url.set_path(&format!("{}{path}", self.base.path()));
        let request = match body {
            Some(body) => self
                .client
                .post(url)
                .header(CONTENT_TYPE, "application/json")
                .body(body),
            None => self.client.get(url),
        };
        let header = bearer(&key).map_err(|e| (None, e))?;
        drop(key);
        self.audit()?;
        let response = request
            .header(AUTHORIZATION, header)
            .send()
            .await
            .map_err(|_| (None, ModelError::Interrupted))?;
        if response.status().is_success() {
            return Ok(response);
        }
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        #[derive(Deserialize)]
        struct ProviderError {
            code: Option<String>,
        }
        #[derive(Deserialize)]
        struct Envelope {
            error: ProviderError,
        }
        let code = read_body(response, 64 * 1024)
            .await
            .ok()
            .and_then(|body| serde_json::from_slice::<Envelope>(&body).ok())
            .and_then(|env| env.error.code)
            .unwrap_or_default();
        Err((Some(status), errors::classify(status, &code, &headers)))
    }

    pub(super) async fn retry(
        &self,
        (status, error): (Option<u16>, ModelError),
        retries: &mut u32,
        stream: bool,
    ) -> Result<(), ModelError> {
        let local = matches!(self.access, Access::Ollama(_));
        let error = if local && status == Some(200) {
            ollama::stream_error(error)
        } else {
            error
        };
        let discard = !local && stream && (status == Some(200) || error == ModelError::Interrupted);
        (self.report)(Report::Failure {
            status,
            error: error.clone(),
            may_have_been_billed: discard,
        });
        // Preserve a terminal 429 for the controller without changing retry policy.
        if !local
            && status == Some(429)
            && ((*retries >= 2 && matches!(error, ModelError::Busy { .. }))
                || matches!(&error,ModelError::Rejected{code,..} if code=="retry_disabled"))
        {
            return Err(ModelError::NeedsUser {
                code: "rate_limit".into(),
            });
        }
        if local || *retries >= 2 {
            return Err(error);
        }
        let wait = match error {
            ModelError::Interrupted => None,
            ModelError::Busy { retry_after } => retry_after,
            _ => return Err(error),
        };
        let delay = errors::delay(wait, *retries);
        *retries += 1;
        (self.report)(Report::Retry {
            reason: errors::guidance(&error),
            delay,
            discard,
        });
        tokio::time::sleep(delay).await;
        Ok(())
    }
}

pub(super) async fn read_body(mut response: Response, limit: usize) -> Result<Vec<u8>, ModelError> {
    let mut data = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| ModelError::Interrupted)?
    {
        if chunk.len() > limit - data.len() {
            return Err(ModelError::InvalidItem);
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

fn bearer(key: &SecretString) -> Result<HeaderValue, ModelError> {
    let secret = key.expose_secret();
    if secret.is_empty() || !secret.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(reject("invalid_key"));
    }
    let bearer = SecretString::from(format!("Bearer {secret}"));
    let mut authorization =
        HeaderValue::from_str(bearer.expose_secret()).map_err(|_| reject("invalid_key"))?;
    authorization.set_sensitive(true);
    Ok(authorization)
}
