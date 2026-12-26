use super::*;
use std::{cell::Cell, net::IpAddr};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

type Test = Result<(), Box<dyn std::error::Error>>;

#[tokio::test]
async fn the_blocking_broker_times_out_without_returning_partial_payloads() -> Test {
    let reply =
        tokio::task::spawn_blocking(|| bounded(std::future::pending(), Duration::from_millis(5)))
            .await?;
    assert_eq!(reply, FAILED);
    Ok(())
}

#[tokio::test]
async fn upstream_connect_uses_only_the_pinned_address_and_never_the_origin_or_path() -> Test {
    struct InMemoryProxy(Option<tokio::io::DuplexStream>);
    impl Service<Uri> for InMemoryProxy {
        type Response = TokioIo<tokio::io::DuplexStream>;
        type Error = std::io::Error;
        type Future = std::future::Ready<Result<Self::Response, Self::Error>>;
        fn poll_ready(
            &mut self,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Result<(), Self::Error>> {
            std::task::Poll::Ready(Ok(()))
        }
        fn call(&mut self, uri: Uri) -> Self::Future {
            assert_eq!(uri, "http://proxy.example.com:8080/");
            std::future::ready(
                self.0
                    .take()
                    .map(TokioIo::new)
                    .ok_or_else(|| std::io::Error::other("repeated connection")),
            )
        }
    }
    let target = Uri::from_static("https://registry.npmjs.org/pkg?secret");
    let proxy = Matcher::builder()
        .https("http://proxy.example.com:8080")
        .build()
        .intercept(&target)
        .ok_or("proxy")?;
    let address = "104.16.24.34:443".parse()?;
    let (client, mut server) = tokio::io::duplex(2048);
    let (mut tunnel, endpoint) =
        connect_request(&proxy, InMemoryProxy(Some(client)), address).ok_or("proxy refused")?;
    let peer = tokio::spawn(async move {
        let mut data = Vec::new();
        while !data.ends_with(b"\r\n\r\n") {
            data.push(server.read_u8().await?);
        }
        server.write_all(b"HTTP/1.1 403 Forbidden\r\n\r\n").await?;
        Ok::<_, std::io::Error>(data)
    });
    assert!(tunnel.call(endpoint).await.is_err());
    assert_eq!(
        peer.await??,
        b"CONNECT 104.16.24.34:443 HTTP/1.1\r\nHost: 104.16.24.34:443\r\n\r\n"
    );
    let unsupported = Matcher::builder()
        .https("socks5h://proxy.example.com:8080")
        .build()
        .intercept(&target)
        .ok_or("proxy")?;
    assert!(connect_request(&unsupported, (), address).is_none());
    Ok(())
}

#[tokio::test]
async fn oversize_content_length_is_rejected_before_waiting_for_body_bytes() -> Test {
    let (client, mut server) = tokio::io::duplex(1024);
    let target = Uri::from_static("https://example.com/");
    let produce = async {
        let mut data = vec![];
        while !data.ends_with(b"\r\n\r\n") {
            data.push(server.read_u8().await?);
        }
        server
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1048577\r\n\r\n")
            .await
    };
    let (reply, sent) = tokio::time::timeout(Duration::from_millis(500), async {
        tokio::join!(get(client, &target), produce)
    })
    .await?;
    sent?;
    assert_eq!(reply, FAILED);
    Ok(())
}

#[test]
fn domains_are_exact_canonical_ascii_names_only() {
    assert_eq!(
        domain("Registry.NPMJS.Org").as_deref(),
        Some("registry.npmjs.org")
    );
    assert_eq!(domain("01.a-b.co.uk").as_deref(), Some("01.a-b.co.uk"));
    for invalid in [
        "",
        "registry",
        " localhost ",
        "localhost",
        "a.localhost",
        "a.local",
        "a.internal",
        "a.home.arpa",
        "a.lan",
        "a.test",
        "a.invalid",
        "a.onion",
        "a.alt",
        "1.2.3.4",
        "127.1",
        "0177.0.1",
        "0x7f.0x0.0.1",
        "2130706433",
        "0x7f000001",
        "::1",
        "[::1]",
        "[::ffff:7f00:1]",
        "name.1",
        "name.x",
        "name.00ab",
        "name.0xFF",
        "example.com:443",
        "user@example.com",
        "a..com",
        ".example.com",
        "example.com.",
        "example.com\n",
        "EXAMPLE_COM.ORG",
        "a-b-.com",
        "-a.com",
        "*.com",
        "a.中文",
        "a。com",
        "%65xample.com",
        "example.com/path",
        "http://example.com",
    ] {
        assert_eq!(domain(invalid), None, "{invalid:?}");
    }
    assert_eq!(domain(&format!("{}.net", "a".repeat(64))), None);
    assert_eq!(domain(&format!("{}org", "aa.".repeat(84))), None);
}

#[test]
fn authorization_observes_one_domain_before_any_resolution_or_download() {
    for scheme in ["http", "https"] {
        let called = Cell::new(false);
        let download = |target: Uri| {
            assert!(called.get());
            assert_eq!(target, "https://registry.npmjs.org/pkg/%40scope?ver=1");
            (200, b"fixture".to_vec())
        };
        let authorize = |host: &str| {
            assert!(!called.replace(true));
            assert_eq!(host, "registry.npmjs.org");
            true
        };
        assert_eq!(
            dispatch(
                &format!("{scheme}://REGISTRY.npmjs.org/pkg/%40scope?ver=1"),
                authorize,
                download
            ),
            (200, b"fixture".to_vec())
        );
    }
    let mut seen = None;
    let denied = dispatch(
        "http://registry.npmjs.org.other.com/",
        |host| {
            seen = Some(host.to_owned());
            host == "registry.npmjs.org"
        },
        |_| panic!("must not resolve a denied name"),
    );
    assert_eq!(seen.as_deref(), Some("registry.npmjs.org.other.com"));
    assert_eq!(denied, (403, vec![]));
}

#[test]
fn malformed_requests_are_reported_once_and_denied_even_if_the_callback_allows() {
    let long = format!("http://example.com/{}", "a".repeat(8192));
    for url in [
        "",
        "example.com:443",
        "file:///etc",
        "CONNECT example.com:443",
        "/relative",
        "http://example.com",
        "http://example.com:80/",
        "https://example.com:443/",
        "http://127.1/x",
        "http://example.com@other.org/",
        "http://@example.com/",
        "http://example.com./",
        "http://example.com\\@other.org/",
        "http://example.com//other.org/",
        "http://example.com/a?x=y#fragment",
        "http://example.com/%0d%0aInjected",
        "http://example.com/%00",
        "http://example.com/a b",
        "http://example.com/a\r\nHost: b.org",
        "http://example.com/%",
        "https://example.com/%xx",
        &long,
    ] {
        let mut observed = None;
        let result = dispatch(
            url,
            |host| {
                observed = Some(host.to_owned());
                true
            },
            |_| panic!("invalid destination"),
        );
        assert_eq!(observed.as_deref(), Some(""), "{url:?}");
        assert_eq!(result, (403, vec![]));
    }
}

#[test]
fn private_or_special_answers_reject_the_entire_lookup_and_only_one_public_address_is_pinned()
-> Test {
    let address = |s: &str| s.parse::<IpAddr>().map(|ip| SocketAddr::new(ip, 443));
    let v4 = address("104.16.24.34")?;
    let v6 = address("2606:4700::6810:1822")?;
    assert_eq!(pin([v6, v4]), Some(v4));
    assert_eq!(pin([v6]), Some(v6));
    assert_eq!(pin([]), None);
    assert_eq!(pin([SocketAddr::new(v4.ip(), 80)]), None);
    for invalid in [
        "0.0.0.0",
        "0.1.2.3",
        "10.1.2.3",
        "100.64.0.1",
        "100.127.255.255",
        "127.9.8.7",
        "169.254.169.254",
        "172.16.0.1",
        "192.0.0.2",
        "192.0.2.1",
        "192.88.99.1",
        "192.168.2.3",
        "198.18.0.1",
        "198.19.0.1",
        "198.51.100.2",
        "203.0.113.1",
        "224.0.0.1",
        "240.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "::ffff:127.0.0.1",
        "64:ff9b::7f00:1",
        "fc00::1",
        "fe80::1",
        "ff02::1",
        "2001:db8::1",
        "3fff::1",
        "2002:7f00:1::",
        "2001::1",
        "2001:2::1",
    ] {
        assert_eq!(pin([v4, address(invalid)?]), None, "{invalid}");
    }
    Ok(())
}

async fn exchange(response: Vec<u8>) -> Result<(Reply, String), Box<dyn std::error::Error>> {
    let (stream, mut server) = tokio::io::duplex(8192);
    let peer = tokio::spawn(async move {
        let mut request = vec![];
        while !request.ends_with(b"\r\n\r\n") {
            request.push(server.read_u8().await?);
        }
        // Early closure is expected when the headers alone cause rejection.
        let _ = server.write_all(&response).await;
        Ok::<_, std::io::Error>(request)
    });
    let reply = get(stream, &Uri::from_static("https://example.com/pkg?id=2")).await;
    Ok((reply, String::from_utf8(peer.await??)?))
}

#[tokio::test]
async fn one_origin_form_get_without_caller_headers_and_no_redirect_or_error_body() -> Test {
    let (result, request) =
        exchange(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ndata".to_vec()).await?;
    assert_eq!(result, (200, b"data".to_vec()));
    assert_eq!(
        request.to_ascii_lowercase(),
        "get /pkg?id=2 http/1.1\r\nhost: example.com\r\nconnection: close\r\n\r\n"
    );
    for status in [302, 307, 503] {
        let wire = format!(
            "HTTP/1.1 {status} Error\r\nLocation: https://other.org/\r\nContent-Length: 6\r\n\r\nsecret"
        );
        let (result, _) = exchange(wire.into_bytes()).await?;
        assert_eq!(result, (502, vec![]));
    }
    Ok(())
}

#[tokio::test]
async fn enforces_the_body_limit_even_for_chunked_and_truncated_streams() -> Test {
    let mut ok = format!("HTTP/1.1 200 OK\r\nContent-Length: {LIMIT}\r\n\r\n").into_bytes();
    ok.extend(vec![1; LIMIT]);
    assert_eq!(exchange(ok).await?.0, (200, vec![1; LIMIT]));
    let mut huge = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n",
        LIMIT + 1
    )
    .into_bytes();
    huge.extend(vec![2; LIMIT + 1]);
    huge.extend_from_slice(b"\r\n0\r\n\r\n");
    for response in [
        huge,
        b"HTTP/1.1 200 OK\r\nContent-Length: 1048577\r\n\r\n".to_vec(),
        b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nab".to_vec(),
    ] {
        assert_eq!(exchange(response).await?.0, (502, vec![]));
    }
    Ok(())
}
