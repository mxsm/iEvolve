//! A single, host-controlled HTTPS download for a brokered request.
use http_body_util::{BodyExt, Empty, Limited};
use hyper::{
    Request, StatusCode, Uri,
    body::{Body, Bytes},
    client::conn::http1,
    header,
};
use hyper_tls::{HttpsConnector, MaybeHttpsStream};
use hyper_util::{
    client::{
        legacy::connect::{HttpConnector, proxy::Tunnel},
        proxy::matcher::{Intercept, Matcher},
    },
    rt::TokioIo,
};
use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpStream, lookup_host},
};
use tokio_native_tls::{TlsConnector, native_tls};
use tower_service::Service;

type Reply = (u16, Vec<u8>);
pub mod model;
const LIMIT: usize = 1024 * 1024;
const FAILED: Reply = (502, Vec::new());
const DENIED: Reply = (403, Vec::new());

/// Canonical key for an exact host grant. Parse the original authority before
/// any URL library can normalize away credentials, ports or numeric addresses.
pub fn domain(name: &str) -> Option<String> {
    if name.len() > 253 || !name.is_ascii() {
        return None;
    }
    let name = name.to_ascii_lowercase();
    let (_, suffix) = name.rsplit_once('.')?;
    if suffix.len() < 2
        || !suffix.bytes().all(|c| c.is_ascii_alphabetic())
        || matches!(
            suffix,
            "alt"
                | "arpa"
                | "corp"
                | "example"
                | "home"
                | "internal"
                | "intranet"
                | "invalid"
                | "lan"
                | "local"
                | "localhost"
                | "onion"
                | "private"
                | "test"
        )
    {
        return None;
    }
    let valid = name.split('.').all(|label| {
        (1..=63).contains(&label.len())
            && !label.starts_with('-')
            && !label.ends_with('-')
            && !label.starts_with("xn--")
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    });
    valid.then_some(name)
}

/// Use the download broker's exact parser before a web approval prompt.
pub fn web_domain(url: &str) -> Option<String> {
    url.strip_prefix("https://")?;
    target(url)?.host().map(str::to_owned)
}

fn target(url: &str) -> Option<Uri> {
    if url.len() > 8192 || !url.bytes().all(|b| b.is_ascii_graphic()) || url.contains(['#', '\\']) {
        return None;
    }
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))?;
    let split = rest.find('/')?;
    let host = domain(&rest[..split])?;
    let path = &rest[split..];
    if path.starts_with("//") {
        return None;
    }
    for (i, _) in path.match_indices('%') {
        let byte = u8::from_str_radix(path.get(i + 1..i + 3)?, 16).ok()?;
        if byte.is_ascii_control() || byte == b'\\' {
            return None;
        }
    }
    Uri::builder()
        .scheme("https")
        .authority(host)
        .path_and_query(path)
        .build()
        .ok()
}

/// Called on the host broker's blocking thread. Invalid requests are audited
/// with an empty host. No DNS or proxy lookup takes place before approval.
pub fn fetch(url: &str, authorize: impl FnOnce(&str) -> bool) -> Reply {
    dispatch(url, authorize, |target| {
        bounded(download(target), Duration::from_secs(15))
    })
}

fn bounded(task: impl Future<Output = Option<Reply>>, limit: Duration) -> Reply {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return FAILED;
    };
    let reply = runtime.block_on(async { tokio::time::timeout(limit, task).await });
    // An OS resolver call may outlive its timeout. It cannot open a
    // connection after the scoped download future has been dropped.
    runtime.shutdown_background();
    reply.ok().flatten().unwrap_or(FAILED)
}

fn dispatch(
    url: &str,
    authorize: impl FnOnce(&str) -> bool,
    send: impl FnOnce(Uri) -> Reply,
) -> Reply {
    let Some(target) = target(url) else {
        let _ = authorize("");
        return DENIED;
    };
    if target.host().is_some_and(authorize) {
        send(target)
    } else {
        DENIED
    }
}

pub fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !v4.is_private()
                && !v4.is_loopback()
                && !v4.is_link_local()
                && !v4.is_documentation()
                && !matches!(
                    v4.octets(),
                    [0 | 224.., ..]
                        | [100, 64..=127, ..]
                        | [168, 63, 129, 16]
                        | [192, 0, 0, _]
                        | [192, 88, 99, _]
                        | [198, 18..=19, ..]
                )
        }
        IpAddr::V6(v6) => {
            // Global unicast only. Exclude protocol assignments, documentation
            // prefixes and 6to4. This also excludes mapped IPv4 and NAT64.
            let [first, second, ..] = v6.segments();
            (0x2000..=0x3fff).contains(&first)
                && !matches!(
                    (first, second),
                    (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff)
                )
        }
    }
}

fn pin(answers: impl IntoIterator<Item = SocketAddr>) -> Option<SocketAddr> {
    let mut selected: Option<SocketAddr> = None;
    for address in answers {
        if address.port() != 443 || !public(address.ip()) {
            return None;
        }
        if selected.is_none_or(|current| current.is_ipv6() && address.is_ipv4()) {
            selected = Some(address);
        }
    }
    selected
}

fn connect_request<C>(
    proxy: &Intercept,
    connector: C,
    address: SocketAddr,
) -> Option<(Tunnel<C>, Uri)> {
    if !matches!(proxy.uri().scheme_str(), Some("http" | "https")) {
        return None;
    }
    let mut tunnel = Tunnel::new(proxy.uri().clone(), connector);
    if let Some(auth) = proxy.basic_auth() {
        tunnel = tunnel.with_auth(auth.clone());
    }
    // A domain CONNECT would let the proxy resolve the name again. The
    // broker alone can open this hop, to the validated numeric endpoint.
    let pinned = format!("https://{address}/").parse().ok()?;
    Some((tunnel, pinned))
}

async fn download(target: Uri) -> Option<Reply> {
    Some(get(verified_stream(&target).await?, &target).await)
}

async fn verified_stream(
    target: &Uri,
) -> Option<impl AsyncRead + AsyncWrite + Unpin + Send + 'static> {
    let name = target.host()?;
    // Absolute DNS query, without a machine-specific search suffix.
    let absolute = format!("{name}.");
    let address = pin(lookup_host((absolute.as_str(), 443)).await.ok()?)?;
    let tls = TlsConnector::from(native_tls::TlsConnector::new().ok()?);
    let route = Matcher::from_system().intercept(target);
    let stream = if let Some(proxy) = route {
        let mut http = HttpConnector::new();
        http.enforce_http(false);
        let connector = HttpsConnector::from((http, tls.clone()));
        let (mut tunnel, pinned) = connect_request(&proxy, connector, address)?;
        tunnel.call(pinned).await.ok()?
    } else {
        MaybeHttpsStream::Http(TokioIo::new(TcpStream::connect(address).await.ok()?))
    };
    tls.connect(name, TokioIo::new(stream)).await.ok()
}

async fn get<T: AsyncRead + AsyncWrite + Unpin + Send + 'static>(stream: T, target: &Uri) -> Reply {
    let Some((name, path)) = target.host().zip(target.path_and_query()) else {
        return FAILED;
    };
    let Ok(request) = Request::get(path.as_str())
        .header(header::HOST, name)
        .header(header::CONNECTION, "close")
        .body(Empty::<Bytes>::new())
    else {
        return FAILED;
    };
    let Ok((mut sender, connection)) = http1::handshake(TokioIo::new(stream)).await else {
        return FAILED;
    };
    tokio::spawn(connection);
    let Ok(response) = sender.send_request(request).await else {
        return FAILED;
    };
    if response.status() != StatusCode::OK || response.body().size_hint().lower() > LIMIT as u64 {
        return FAILED;
    }
    match Limited::new(response.into_body(), LIMIT).collect().await {
        Ok(body) => (200, body.to_bytes().to_vec()),
        Err(_) => FAILED,
    }
}

#[cfg(test)]
mod tests;
