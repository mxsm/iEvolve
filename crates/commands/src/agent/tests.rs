use super::*;
use std::{thread, time::Instant};

#[test]
fn do_not_signal_a_worker_that_already_sent_its_collection_frame() {
    for active in [b"".as_slice(), b"AZ\n", b"Aready\nZ", b"PAAAA\nMQQ==\n"] {
        assert!(needs_signal(active));
    }
    for done in [b"Z\n".as_slice(), b"Aready\nZ\n", b"AZ\nMQQ==\nZ\n\x00\xff"] {
        assert!(!needs_signal(done));
    }
}

#[test]
#[ignore = "requires the local agent runner"]
fn collect_after_a_short_lived_worker_without_an_extra_shutdown_frame() -> io::Result<()> {
    let mut agent = launch("print('ready',flush=True)", Duration::from_secs(8))?;
    assert_eq!(line(&mut agent)?, b"ready");
    let start = Instant::now();
    while needs_signal(&agent.pending) && start.elapsed() < Duration::from_secs(3) {
        agent.read_pending()?;
        thread::sleep(Duration::from_millis(10));
    }
    assert!(!needs_signal(&agent.pending));
    let (status, edits) = agent.finish(false)?;
    assert_eq!(status.status, Some(0));
    assert!(edits.is_empty());
    Ok(())
}

fn launch(program: &str, limit: Duration) -> io::Result<Agent> {
    Agent::open(
        vec![("client.ini".into(), "old".into())],
        &["python3".into(), "-I".into(), "-c".into(), program.into()],
        &BTreeMap::new(),
        &[],
        limit,
    )
}
fn line(child: &mut Agent) -> io::Result<Vec<u8>> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        match child.poll()? {
            Some(Frame::Line(line)) => return Ok(line),
            Some(Frame::Model(_) | Frame::Mcp(_)) => break,
            Some(Frame::Finished) => break,
            None => thread::sleep(Duration::from_millis(10)),
        }
    }
    Err(io::Error::other("no line"))
}

#[test]
#[ignore = "requires the local Linux command bridge"]
fn collect_even_after_the_agent_is_killed() -> io::Result<()> {
    let mut agent = launch(
        r#"import sys,os,socket,pathlib
assert pathlib.Path.cwd().name == 'work'
assert not (pathlib.Path.home() / 'token').exists()
(pathlib.Path.home() / 'token').write_text('private')
pathlib.Path('client.ini').write_text('new')
print('ready',flush=True)
print(input(),flush=True)
sys.stdin.read()
"#,
        Duration::from_secs(20),
    )?;
    assert_eq!(line(&mut agent)?, b"ready");
    agent.send(b"Z")?;
    assert_eq!(line(&mut agent)?, b"Z");
    let (status, files) = agent.finish(true)?;
    assert_ne!(status.status, Some(0));
    assert_eq!(files, vec![("client.ini".into(), "new".into())]);
    let mut next = launch(
        "import os;print(os.path.exists(os.path.expanduser('~/token')),flush=True)",
        Duration::from_secs(5),
    )?;
    assert_eq!(line(&mut next)?, b"False");
    assert_eq!(next.finish(false)?.0.status, Some(0));
    Ok(())
}
#[test]
#[ignore = "requires the local Linux command bridge"]
fn time_limit_preserves_changes_and_bad_links_never_escape() -> io::Result<()> {
    let child = launch(
        "import time;open('client.ini','w').write('new');time.sleep(60)",
        Duration::from_secs(1),
    )?;
    let (status, changes) = child.finish(false)?;
    assert_eq!(status.status, Some(124));
    assert_eq!(changes.len(), 1);
    let child = launch(
        "import os;os.symlink('/etc','untrusted')",
        Duration::from_secs(5),
    )?;
    let (status, changes) = child.finish(false)?;
    assert!(status.unsupported && changes.is_empty());
    Ok(())
}
#[test]
#[ignore = "requires the Linux command bridge"]
fn only_the_exact_chat_route_crosses_the_bridge() -> io::Result<()> {
    let script = r#"import socket, os, urllib.parse
url = urllib.parse.urlsplit(os.environ['IEVOLVE_MODEL_URL'])
path = b'POST ' + url.path.encode() + b'/chat/completions HTTP/1.1\r\n'
host = b'Host: ' + url.netloc.encode() + b'\r\n'
body = b'Content-Type: application/json\r\nContent-Length: 2\r\n\r\n{}'
for req in [b'CONNECT example.com:443 HTTP/1.1\r\n\r\n', path+b'Host: example.com\r\n'+body,
            path+host+b'Content-Length: 2\r\n'+body,path+host+b'Transfer-Encoding: chunked\r\n'+body,
            path.replace(b'chat/completions',b'feedback')+host+body,
            path+host+b'Authorization: Bearer fake\r\n'+body]:
    with socket.create_connection((url.hostname,url.port),5) as sock:
        sock.sendall(req)
        print(sock.makefile('rb').read().split(b'\r\n')[0].decode(),flush=True)
"#;
    let mut agent = Agent::open_proxied(
        vec![],
        &["python3".into(), "-I".into(), "-c".into(), script.into()],
        &BTreeMap::new(),
        &[],
        Duration::from_secs(20),
    )?;
    for i in 0..6 {
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            assert!(Instant::now() < deadline);
            match agent.poll()? {
                Some(Frame::Model(body)) => {
                    if i == 5 {
                        assert_eq!(body, b"{}");
                        agent.respond(200, b"data: [DONE]\n\n")?;
                    } else {
                        assert!(body.is_empty());
                        agent.respond(403, b"")?;
                    }
                    break;
                }
                None => thread::sleep(Duration::from_millis(10)),
                frame => return Err(io::Error::other(format!("unexpected {frame:?}"))),
            }
        }
        assert!(line(&mut agent)?.starts_with(if i == 5 {
            b"HTTP/1.1 200"
        } else {
            b"HTTP/1.1 403"
        }));
    }
    assert_eq!(agent.finish(false)?.0.status, Some(0));
    Ok(())
}

#[test]
#[ignore = "requires the Linux command bridge"]
fn responses_endpoint_rejects_chat_and_kills_the_idle_worker() -> io::Result<()> {
    let script = r#"import socket, os, urllib.parse
url = urllib.parse.urlsplit(os.environ['IEVOLVE_MODEL_URL'])
for route in ('chat/completions', 'responses?x', 'responses'):
    with socket.create_connection((url.hostname,url.port),5) as sock:
        sock.sendall(('POST '+url.path+'/'+route+' HTTP/1.1\r\nHost: '+url.netloc+'\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}').encode())
        sock.makefile('rb').read()
"#;
    let mut agent = Agent::open_responses(
        vec![],
        &["python3".into(), "-I".into(), "-c".into(), script.into()],
        &BTreeMap::new(),
        &[],
        Duration::from_secs(15),
    )?;
    for expected in [b"".as_slice(), b"", b"{}"] {
        loop {
            match agent.poll()? {
                None => thread::sleep(Duration::from_millis(10)),
                Some(Frame::Model(body)) => {
                    assert_eq!(body, expected);
                    break;
                }
                _ => return Err(io::Error::other("missing request")),
            }
        }
        if expected.is_empty() {
            agent.respond(403, b"")?;
        }
    }
    let (status, changes) = agent.finish(true)?;
    assert_eq!(status.status, Some(137));
    assert!(changes.is_empty());
    Ok(())
}

#[test]
#[ignore = "needs the Linux command bridge"]
fn only_an_opted_in_agent_can_reach_its_private_mcp_channel() -> io::Result<()> {
    let script = r#"import subprocess,sys,pathlib,os
p=pathlib.Path(os.environ['TMPDIR']) / 'ievolve-mcp.py'
assert p.exists()
r=subprocess.run([sys.executable,'-I','-S',str(p)],input=b'{"id":1}\n{"id":2}\n',stdout=subprocess.PIPE,check=True)
print(r.stdout.strip().decode(),flush=True)
"#;
    let mut agent = Agent::open_task(
        vec![],
        &["python3", "-I", "-c", script].map(String::from),
        &BTreeMap::new(),
        &[],
        Duration::from_secs(10),
        false,
    )?;
    for (request, reply) in [(br#"{"id":1}"#, b"".as_slice()), (br#"{"id":2}"#, b"reply")] {
        loop {
            match agent.poll()? {
                Some(Frame::Mcp(body)) => {
                    assert_eq!(body, request);
                    agent.reply_mcp(reply)?;
                    break;
                }
                None => thread::sleep(Duration::from_millis(10)),
                _ => return Err(io::Error::other("no MCP call")),
            }
        }
    }
    assert_eq!(line(&mut agent)?, b"reply");
    assert_eq!(agent.finish(false)?.0.status, Some(0));
    let mut other = launch(
        "import os;print(os.path.exists(os.path.join(os.environ['TMPDIR'],'ievolve-mcp.sock')),flush=True)",
        Duration::from_secs(5),
    )?;
    assert_eq!(line(&mut other)?, b"False");
    assert_eq!(other.finish(false)?.0.status, Some(0));
    Ok(())
}
