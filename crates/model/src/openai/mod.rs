pub mod deepseek;
mod errors;
mod ollama;
mod pricing;
mod search;
mod sse;
mod stream;
mod transport;
pub use search::{SEARCH_FEE, Search};

pub use errors::guidance;
pub use ollama::{LOCAL_EFFORT, LOCAL_MODEL, local_body};
pub use pricing::{PriceTable, Rates};
pub use transport::response_body;

use ievolve_core::{
    BoxFut, Item, ModelError, ModelProvider, ModelRequest, ModelStream, NewInput, Stop, Usage,
};
use reqwest::{Client, Url};
use std::{sync::Arc, time::Duration};

pub const DEFAULT_MODEL: &str = "gpt-6.1-terra";
pub const DEFAULT_EFFORT: &str = "medium";

/// Attempt-level notices are separate from committed conversation events.
#[derive(Clone, Debug)]
pub enum Report {
    Failure {
        status: Option<u16>,
        error: ModelError,
        may_have_been_billed: bool,
    },
    Retry {
        reason: &'static str,
        delay: Duration,
        discard: bool,
    },
    Usage {
        usage: Usage,
        usd_micros: u64,
        stop: Stop,
    },
    Filtered(String),
}

/// Reauthorize and sanitize each outbound attempt, including retries.
pub struct Authorized {
    pub key: secrecy::SecretString,
    pub request: Option<ModelRequest>,
}

type Authorize = dyn Fn(Option<ModelRequest>) -> Result<Authorized, ModelError> + Send + Sync;
type Before = dyn Fn(&ModelRequest) -> Result<ModelRequest, ModelError> + Send + Sync;
type Audit = dyn Fn(&str) -> Result<(), ModelError> + Send + Sync;

#[derive(Clone)]
enum Access {
    Cloud(Arc<Authorize>),
    DeepSeek(Arc<Authorize>),
    Ollama(Arc<Before>),
}

#[derive(Clone)]
pub struct OpenAi {
    audit: Option<Arc<Audit>>,
    client: Client,
    base: Url,
    access: Access,
    prices: Arc<PriceTable>,
    report: Arc<dyn Fn(Report) + Send + Sync>,
}

impl ModelProvider for OpenAi {
    fn encode(&self, input: NewInput) -> Result<Item, ModelError> {
        crate::encode(input)
    }
    fn stream<'a>(
        &'a self,
        request: &'a ModelRequest,
    ) -> BoxFut<'a, Result<Box<dyn ModelStream>, ModelError>> {
        Box::pin(async move {
            self.access.validate(request)?;
            self.prices.estimate(&request.model, &Usage::default())?;
            Ok(stream::start(self.clone(), request.clone()))
        })
    }
}
