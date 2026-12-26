use super::*;
use std::{thread, time::Instant};

#[test]
#[ignore = "requires the WSL2 or Linux command sandbox"]
fn stdin_stdout_are_framed_and_environment_is_explicit() -> io::Result<()> {
    let code = r#"
import os, sys, socket, json
print('diagnostic',file=sys.stderr,flush=True)
assert open('/proc/self/environ','rb').read()==b'CART_FLAG=selected\x00'
assert os.environ['CART_FLAG']=='selected'
assert open('demo').read()=='cart'
try:
    open('demo','w')
    sys.exit(1)
except OSError: pass
assert all(name=='lo' for _,name in socket.if_nameindex())
for line in sys.stdin.buffer:
    os.write(1,line)
"#;
    let mut pipe = Stdio::open(
        vec![("demo".into(), "cart".into())],
        &[
            "python3".into(),
            "-I".into(),
            "-S".into(),
            "-c".into(),
            code.into(),
        ],
        &BTreeMap::from([("CART_FLAG".into(), "selected".into())]),
        &[],
        Duration::from_secs(20),
        || false,
    )?;
    assert!(pipe.send(b"one\ntwo").is_err());
    pipe.send("一".as_bytes())?;
    pipe.send(b"two")?;
    let start = Instant::now();
    for expected in ["一", "two"] {
        loop {
            if let Some(data) = pipe.try_line()? {
                assert_eq!(data, expected.as_bytes());
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(6));
            thread::sleep(Duration::from_millis(10));
        }
    }
    let start = Instant::now();
    drop(pipe);
    assert!(start.elapsed() < Duration::from_secs(4));
    Ok(())
}
