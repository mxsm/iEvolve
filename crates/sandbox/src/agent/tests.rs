use super::*;
use std::{thread, time::Instant};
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
            Some(Frame::Finished) => break,
            None => thread::sleep(Duration::from_millis(10)),
        }
    }
    Err(io::Error::other("no line"))
}

#[test]
#[ignore = "requires the real writable sandbox"]
fn collect_even_after_the_agent_is_killed() -> io::Result<()> {
    let mut agent = launch(
        r#"import sys,os,socket,pathlib
assert os.getcwd()=='/workspace'
assert not os.path.exists('/home/user/token')
assert os.environ.get('HOME')=='/home/user'
assert socket.socket().connect_ex(('192.0.2.1',80))!=0
pathlib.Path('/home/user/token').write_text('private')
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
        "import os;print(os.path.exists('/home/user/token'),flush=True)",
        Duration::from_secs(5),
    )?;
    assert_eq!(line(&mut next)?, b"False");
    assert_eq!(next.finish(false)?.0.status, Some(0));
    Ok(())
}
#[test]
#[ignore = "requires the real writable sandbox"]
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
