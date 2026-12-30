use super::*;

pub(super) type Broker<'a> = dyn Fn(&str) -> (u16, Vec<u8>) + 'a;

const BODY_LIMIT: usize = 1024 * 1024;
const TARGET_LIMIT: usize = 4096;
const REQUEST_LIMIT: usize = 8;
pub(super) const MAX_PREFIX: usize = REQUEST_LIMIT * (5 + TARGET_LIMIT);

// Every request precedes its reply. Only the trusted host writes IP1 frames.
// Command output is a field of the final IW1 frame, never parsed as a request.
fn request(wire: &[u8]) -> io::Result<Option<&str>> {
    if b"IP1".starts_with(wire) || b"IW1".starts_with(wire) {
        return Ok(None);
    }
    let wire = wire.strip_prefix(b"IP1").ok_or_else(unavailable)?;
    let Some((&size, bytes)) = wire.split_first_chunk::<2>() else {
        return Ok(None);
    };
    let size = usize::from(u16::from_le_bytes(size));
    if size > TARGET_LIMIT || bytes.len() > size {
        return Err(unavailable());
    }
    if bytes.len() < size {
        return Ok(None);
    }
    if size != 0
        && (!bytes.starts_with(b"http://")
            || matches!(bytes.get(7), None | Some(b'/' | b'?' | b'#'))
            || !bytes.iter().all(u8::is_ascii_graphic))
    {
        return Err(unavailable());
    }
    std::str::from_utf8(bytes)
        .map(Some)
        .map_err(|_| unavailable())
}

fn reply(url: &str, broker: &Broker<'_>) -> Vec<u8> {
    let (status, body) = broker(url);
    let (status, body) = if url.is_empty() {
        (
            403,
            b"Only HTTP GET through the proxy is supported. Direct network access is blocked."
                .to_vec(),
        )
    } else if body.len() > BODY_LIMIT || !matches!(status, 200..=299 | 400..=599) {
        (502, b"Invalid proxy response.".to_vec())
    } else {
        (status, body)
    };
    let mut wire = Vec::with_capacity(6 + body.len());
    wire.extend(status.to_le_bytes());
    wire.extend((body.len() as u32).to_le_bytes());
    wire.extend(body);
    wire
}

pub(super) fn service(
    process: &Process,
    cancelled: &impl Fn() -> bool,
    broker: &Broker<'_>,
) -> io::Result<usize> {
    let mut offset = 0;
    let mut count = 0;
    while !process.is_finished() {
        check(cancelled)?;
        let wire = process.output_since(offset)?;
        if wire.starts_with(b"IW1") {
            break;
        }
        let Some(url) = request(&wire)? else {
            thread::sleep(POLL);
            continue;
        };
        if count == REQUEST_LIMIT {
            return Err(unavailable());
        }
        count += 1;
        offset += wire.len();
        check(cancelled)?;
        let response = reply(url, broker);
        for chunk in response.chunks(64 * 1024) {
            check(cancelled)?;
            if process.is_finished() {
                break;
            }
            process.send(chunk).map_err(|_| unavailable())?;
        }
    }
    Ok(offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::time::Instant;

    #[test]
    fn only_complete_bounded_single_get_frames_reach_the_broker() -> io::Result<()> {
        let url = "http://example.invalid/a%2Fb?q=1";
        let mut wire = b"IP1".to_vec();
        wire.extend((url.len() as u16).to_le_bytes());
        wire.extend(url.as_bytes());
        for n in 0..wire.len() {
            assert_eq!(request(&wire[..n])?, None);
        }
        assert_eq!(request(&wire)?, Some(url));
        assert_eq!(request(b"IP1\0\0")?, Some(""));
        wire.push(0);
        assert!(request(&wire).is_err());
        for bytes in [
            b"IX1".as_slice(),
            b"IP1\x01\x10",
            b"IP1\x01\0\xff",
            b"IP1\x08\0http://\n",
            b"IP1\x07\0http://",
            b"IP1\x08\0http:///",
            b"IP1\x09\0https://a",
        ] {
            assert!(request(bytes).is_err());
        }
        Ok(())
    }

    #[test]
    fn malformed_requests_are_audited_and_unsafe_replies_fail_closed() {
        let count = Cell::new(0);
        let denied = reply("", &|url| {
            assert_eq!(url, "");
            count.set(count.get() + 1);
            (200, b"never".to_vec())
        });
        assert_eq!(count.get(), 1);
        assert!(denied.starts_with(&403u16.to_le_bytes()));
        assert!(!denied.ends_with(b"never"));
        for (code, size) in [(200, BODY_LIMIT + 1), (101, 2), (302, 2), (65535, 2)] {
            let response = reply("http://test.invalid/", &|_| (code, vec![9; size]));
            assert!(response.starts_with(&502u16.to_le_bytes()));
            assert!(response.len() < 1024);
        }
    }

    #[test]
    fn proxy_cancellation_and_timeout_precede_any_dispatch() {
        for (stop, expected) in [
            (true, io::ErrorKind::Interrupted),
            (false, io::ErrorKind::TimedOut),
        ] {
            let result = run_proxied(vec![], "", true, Duration::ZERO, &[], || stop, &|_| {
                panic!("unexpected dispatch")
            });
            assert!(result.is_err_and(|e| e.kind() == expected));
        }
    }

    #[test]
    #[ignore = "requires Bubblewrap, unprivileged user namespaces and curl"]
    fn curl_is_confined_to_one_private_listener_and_only_gets_are_forwarded() -> io::Result<()> {
        let seen = RefCell::new(Vec::new());
        let command = r#"set -eu
test "$http_proxy" = "$HTTP_PROXY"
test "$https_proxy" = "$http_proxy" && test "$HTTPS_PROXY" = "$http_proxy"
test -z "$(cat)"
test -z "$(ls -A /tmp)"
test ! -e /mnt/c && test ! -w .git
python3 -I -S -B -c '
import errno, os, socket, urllib.parse
proxy = urllib.parse.urlsplit(os.environ["http_proxy"])
assert proxy.hostname == "127.0.0.1"
assert all(name == "lo" for _, name in socket.if_nameindex())
for target in [("192.0.2.1", 443), ("192.0.2.1", 8443)]:
    with socket.socket() as s:
        s.settimeout(1)
        assert s.connect_ex(target) == errno.ENETUNREACH
with socket.socket() as s:
    assert s.connect_ex(("127.0.0.1", proxy.port ^ 1)) == errno.ECONNREFUSED
'
printf 'IP1\000\000'
printf 'IW1' >&2
curl -fsS -H 'Secret: excluded' 'http://allowed.invalid/a%2Fb?x=1' > result
test "$(curl -s -o /dev/null -w '%{http_code}' http://blocked.invalid/)" = 403
test "$(curl -s -X POST -o /dev/null -w '%{http_code}' http://allowed.invalid/)" = 403
test "$(curl -s -X CONNECT -o /dev/null -w '%{http_code}' http://allowed.invalid/)" = 403
if curl -s https://allowed.invalid/; then exit 4; fi
cat result"#;
        let (update, changed) = run_proxied(
            vec![],
            command,
            true,
            Duration::from_secs(15),
            &[],
            || false,
            &|url| {
                seen.borrow_mut().push(url.to_owned());
                if url.contains("blocked") {
                    (403, vec![])
                } else {
                    (200, b"mock".to_vec())
                }
            },
        )?;
        assert_eq!(update.status, Some(0), "{update:?}");
        assert_eq!(update.output, "IP1\0\0IW1mock");
        assert_eq!(changed, [("result".into(), "mock".into())]);
        assert_eq!(
            seen.into_inner(),
            [
                "http://allowed.invalid/a%2Fb?x=1",
                "http://blocked.invalid/",
                "",
                "",
                ""
            ]
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
    fn malformed_requests_bodies_and_oversize_headers_never_supply_a_url() -> io::Result<()> {
        let seen = RefCell::new(Vec::new());
        let command = r#"python3 -I -S -B -c '
import os, socket, urllib.parse
proxy = urllib.parse.urlsplit(os.environ["http_proxy"])
start = b"GET http://allowed.invalid/ HTTP/1.1\r\n"
for message in (
    start + b"Content-Length: 1\r\n\r\nx",
    start + b"Transfer-Encoding: chunked\r\n\r\n1\r\nx\r\n0\r\n\r\n",
    start + b"Foo: 1\r\n\tTransfer-Encoding: chunked\r\n\r\n",
    b"GET /relative HTTP/1.1\r\nHost: allowed.invalid\r\n\r\n",
    b"GET http:///missing HTTP/1.1\r\n\r\n",
    b"GET http://allowed.invalid/" + b"a" * 4096 + b" HTTP/1.1\r\n\r\n",
    start + b"X: " + b"a" * (16385 - len(start) - 3),
    start + b"Proxy-Authorization: ignored\r\n\r\n"
):
    with socket.create_connection((proxy.hostname, proxy.port), timeout=3) as client:
        client.sendall(message)
        response = client.makefile("rb").readline()
        code = b"200" if b"Proxy-Authorization" in message else b"403"
        assert response.startswith(b"HTTP/1.1 " + code), response
'"#;
        let (update, changes) = run_proxied(
            vec![],
            command,
            false,
            Duration::from_secs(15),
            &[],
            || false,
            &|url| {
                seen.borrow_mut().push(url.to_owned());
                (200, vec![])
            },
        )?;
        assert_eq!(update.status, Some(0), "{update:?}");
        assert!(changes.is_empty());
        assert_eq!(
            seen.into_inner(),
            ["", "", "", "", "", "", "", "http://allowed.invalid/"]
        );
        Ok(())
    }

    const FETCH: &str = "echo staged > file; curl -s http://allowed.invalid/ > fetched";

    #[test]
    #[ignore = "requires Bubblewrap, unprivileged user namespaces and curl"]
    fn broker_eof_prevents_a_partial_proposal() -> io::Result<()> {
        let process = start_process(
            launcher("proxy-collect", &[])?,
            vec![],
            FETCH,
            false,
            None,
            None,
            &|| false,
        )?;
        let start = Instant::now();
        while !process.is_finished() && request(&process.output_since(0)?)?.is_none() {
            assert!(start.elapsed() < Duration::from_secs(15));
            thread::sleep(POLL);
        }
        // Waiting closes stdin while the bridge is expecting a broker reply.
        let report = process.wait()?;
        assert_ne!(report.outcome, Outcome::Exited(0));
        assert_eq!(request(&report.output)?, Some("http://allowed.invalid/"));
        Ok(())
    }

    #[test]
    #[ignore = "requires Bubblewrap, unprivileged user namespaces and curl"]
    fn interruption_while_waiting_for_a_reply_discards_all_writes() -> io::Result<()> {
        let cancelled = Cell::new(false);
        let result = run_proxied(
            vec![],
            FETCH,
            true,
            Duration::from_secs(15),
            &[],
            || cancelled.get(),
            &|_| {
                cancelled.set(true);
                (200, b"late".to_vec())
            },
        );
        assert!(result.is_err_and(|e| e.kind() == io::ErrorKind::Interrupted));
        let (update, files) = run_proxied(
            vec![],
            FETCH,
            true,
            Duration::from_secs(2),
            &[],
            || false,
            &|_| {
                thread::sleep(Duration::from_secs(3));
                (200, b"late".to_vec())
            },
        )?;
        assert_eq!(update.status, Some(124));
        assert!(files.is_empty());
        Ok(())
    }

    #[test]
    #[ignore = "requires Bubblewrap with working unprivileged user namespaces"]
    fn response_limit_and_request_budget_are_per_command() -> io::Result<()> {
        let count = Cell::new(0);
        let command = r#"python3 -I -S -B -c '
import http.client, os, urllib.parse
proxy = urllib.parse.urlsplit(os.environ["http_proxy"])
for i in range(9):
    client = http.client.HTTPConnection(proxy.hostname, proxy.port, timeout=3)
    try:
        client.request("GET", "http://allowed.invalid/" + str(i))
        response = client.getresponse()
        body = response.read()
        assert i < 8
        if i == 0:
            assert response.status == 502
        else:
            assert response.status == 200 and body == bytes(range(256)) * 4096
    except ConnectionError:
        assert i == 8
    finally:
        client.close()
open("discard", "w").write("done")
'"#;
        let (update, changes) = run_proxied(
            vec![],
            command,
            false,
            Duration::from_secs(20),
            &[],
            || false,
            &|url| {
                count.set(count.get() + 1);
                if url.ends_with("/0") {
                    (200, vec![0; BODY_LIMIT + 1])
                } else {
                    (200, (0..=255u8).cycle().take(BODY_LIMIT).collect())
                }
            },
        )?;
        assert_eq!(update.status, Some(0), "{update:?}");
        assert!(changes.is_empty());
        assert_eq!(count.get(), REQUEST_LIMIT);
        Ok(())
    }
}
