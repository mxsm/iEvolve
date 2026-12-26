//! Check the live project grant for each SDK operation, including cleanup.
use super::{ClientJsonRpcMessage, Operation, Response, exchange};
use futures::stream::BoxStream;
use reqwest::{
    Client,
    header::{HeaderName, HeaderValue},
};
use rmcp::transport::{
    StreamableHttpClientTransport,
    streamable_http_client::{
        SseError, StreamableHttpClient, StreamableHttpClientTransportConfig, StreamableHttpError,
        StreamableHttpPostResponse, StreamableHttpResponseLimits,
    },
};
use sse_stream::Sse;
use std::{collections::HashMap, io, net::SocketAddr, sync::Arc, time::Duration};

type Allow = Arc<dyn Fn() -> bool + Send + Sync>;
type Headers = HashMap<HeaderName, HeaderValue>;
type Session = Arc<str>;
type Error = StreamableHttpError<reqwest::Error>;
const LIMIT: usize = 1024 * 1024;
#[derive(Clone)]
struct Checked {
    client: Client,
    url: Arc<str>,
    allow: Allow,
}
impl Checked {
    fn check(&self, url: &str) -> Result<(), Error> {
        if url != self.url.as_ref() || !(self.allow)() {
            return Err(Error::Io(io::ErrorKind::PermissionDenied.into()));
        }
        Ok(())
    }
}
impl StreamableHttpClient for Checked {
    type Error = reqwest::Error;
    async fn post_message(
        &self,
        url: Arc<str>,
        item: ClientJsonRpcMessage,
        id: Option<Session>,
        auth: Option<String>,
        headers: Headers,
    ) -> Result<StreamableHttpPostResponse, Error> {
        self.check(&url)?;
        let mut limits = StreamableHttpResponseLimits::default();
        limits.max_sse_event_size = LIMIT;
        limits.max_json_response_size = LIMIT;
        limits.max_error_response_size = 0;
        self.client
            .post_message_with_response_limits(url, item, id, auth, headers, limits)
            .await
    }
    async fn delete_session(
        &self,
        url: Arc<str>,
        id: Session,
        auth: Option<String>,
        headers: Headers,
    ) -> Result<(), Error> {
        self.check(&url)?;
        self.client.delete_session(url, id, auth, headers).await
    }
    async fn get_stream(
        &self,
        url: Arc<str>,
        id: Option<Session>,
        last: Option<String>,
        auth: Option<String>,
        headers: Headers,
    ) -> Result<BoxStream<'static, Result<Sse, SseError>>, Error> {
        self.check(&url)?;
        self.client
            .get_stream_with_max_sse_event_size(url, id, last, auth, headers, LIMIT)
            .await
    }
}

/// The caller validates the domain and pins the approved public address.
pub async fn remote(
    url: &str,
    host: &str,
    ip: SocketAddr,
    allow: Allow,
    op: Operation,
) -> io::Result<Response> {
    let uri = reqwest::Url::parse(url).map_err(super::failed)?;
    if uri.scheme() != "https"
        || uri.host_str() != Some(host)
        || ip.port() != 443
        || uri.port().is_some()
        || !uri.username().is_empty()
        || uri.password().is_some()
        || uri.fragment().is_some()
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let client = Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .resolve(host, ip)
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(super::failed)?;
    start(url, client, allow, op).await
}

async fn start(url: &str, client: Client, allow: Allow, op: Operation) -> io::Result<Response> {
    let mut config = StreamableHttpClientTransportConfig::with_uri(url.to_owned());
    config.allow_stateless = true;
    config.reinit_on_expired_session = false;
    let transport = StreamableHttpClientTransport::with_client(
        Checked {
            client,
            url: url.into(),
            allow,
        },
        config,
    );
    exchange(transport, op).await
}
#[cfg(test)]
mod tests;
