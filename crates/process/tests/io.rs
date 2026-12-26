use ievolve_process::{Outcome, Process, ProcessSpec};
use std::{
    io::{self, IsTerminal, Read, Write},
    time::Duration,
};

type Test = Result<(), Box<dyn std::error::Error>>;

#[test]
fn child() -> Test {
    let mode = std::env::var("PROCESS_TEST").unwrap_or_default();
    match mode.as_str() {
        "output" => {
            let block = [b'a'; 64 * 1024];
            for _ in 0..2048 {
                io::stdout().write_all(&block)?;
                io::stderr().write_all(&block)?;
            }
        }
        "input" => {
            let mut line = String::new();
            io::stdin().read_to_string(&mut line)?;
            assert_eq!(line, "one two");
            print!("stdin-ok");
        }
        "pty" => {
            assert!(io::stdin().is_terminal() && io::stdout().is_terminal());
            let mut line = String::new();
            io::stdin().read_line(&mut line)?;
            assert_eq!(line.trim(), "go");
            println!("terminal-ok");
        }
        "delay" => std::thread::sleep(Duration::from_secs(10)),
        _ => {}
    }
    Ok(())
}

fn spec(dir: &tempfile::TempDir, mode: &str) -> io::Result<ProcessSpec> {
    let mut spec = ProcessSpec::new(std::env::current_exe()?, dir.path());
    spec.args = ["--exact", "child", "--nocapture"]
        .into_iter()
        .map(Into::into)
        .collect();
    spec.env.insert("PROCESS_TEST".into(), mode.into());
    spec.timeout = Duration::from_secs(20);
    Ok(spec)
}

#[test]
fn drains_both_streams_and_retains_only_the_limit() -> Test {
    let dir = tempfile::tempdir()?;
    let mut command = spec(&dir, "output")?;
    command.output_limit = 4097;
    let report = Process::spawn(command)?.wait()?;
    assert_eq!(report.outcome, Outcome::Exited(0));
    assert!(report.total >= 256 * 1024 * 1024);
    assert_eq!(report.output.len(), 4097);
    Ok(())
}

#[test]
fn sends_input_and_closes_the_pipe_on_wait() -> Test {
    let dir = tempfile::tempdir()?;
    let process = Process::spawn(spec(&dir, "input")?)?;
    process.send(b"one ")?;
    process.send(b"two")?;
    let report = process.wait()?;
    assert_eq!(report.outcome, Outcome::Exited(0));
    assert!(String::from_utf8_lossy(&report.output).contains("stdin-ok"));
    Ok(())
}

#[test]
fn pty_is_interactive() -> Test {
    let dir = tempfile::tempdir()?;
    let mut command = spec(&dir, "pty")?;
    command.pty = Some((100, 30));
    let process = Process::spawn(command)?;
    process.send(if cfg!(windows) { b"go\r" } else { b"go\n" })?;
    let report = process.wait()?;
    assert_eq!(
        report.outcome,
        Outcome::Exited(0),
        "{:?}",
        String::from_utf8_lossy(&report.output)
    );
    assert!(String::from_utf8_lossy(&report.output).contains("terminal-ok"));
    Ok(())
}

#[test]
fn deadline_starts_at_spawn() -> Test {
    let dir = tempfile::tempdir()?;
    let mut command = spec(&dir, "delay")?;
    command.timeout = Duration::from_millis(100);
    let process = Process::spawn(command)?;
    std::thread::sleep(Duration::from_millis(350));
    assert_eq!(process.wait()?.outcome, Outcome::TimedOut);
    Ok(())
}
