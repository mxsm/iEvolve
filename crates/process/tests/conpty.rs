#![cfg(windows)]

use std::{
    env, fs,
    io::{self, IsTerminal, Write},
    path::Path,
    process::{self, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const HELPER: &str = env!("CARGO_BIN_EXE_ievolve-host");

#[test]
fn real_conpty() -> io::Result<()> {
    if env::var_os("IEVOLVE_PIPE_FIXTURE").is_some() {
        // A piped child must not be attached to the controller console.
        if let Ok(mut console) = fs::OpenOptions::new().write(true).open(r"\\.\CONOUT$") {
            console.write_all(b"child-attached")?;
        }
        return Ok(());
    }
    // Run this test executable as the interactive fixture as well.
    if env::var_os("IEVOLVE_CONPTY_FIXTURE").is_some() {
        return interactive_fixture();
    }

    for with_path in [true, false] {
        run_bridge(with_path)?;
    }
    Ok(())
}

fn run_bridge(with_path: bool) -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("marker"), "fixture")?;
    let mut command = Command::new(HELPER);
    let system = env::var_os("SystemRoot").ok_or(io::ErrorKind::NotFound)?;
    command
        .current_dir(dir.path())
        .env_clear()
        .env("IEVOLVE_CONPTY_FIXTURE", "yes")
        .env("SystemRoot", &system)
        .env("PATH", Path::new(&system).join("System32"));
    if with_path {
        command.env("IEVOLVE_PTY_PATH", dir.path());
        fs::write(dir.path().join("with_path"), b"")?;
    }
    let mut bridge = command
        .args(["117", "37"])
        .arg(env::current_exe()?)
        .args(["--exact", "real_conpty", "--nocapture"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut input = bridge.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
    let mut sent = false;
    while bridge.try_wait()?.is_none() {
        if Instant::now() > deadline {
            bridge.kill()?;
            let output = bridge.wait_with_output()?;
            panic!("Timed out, sent={sent}, output={output:?}");
        }
        if !sent && dir.path().join("ready").is_file() {
            input.write_all(b"terminal input\r")?;
            sent = true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let result = bridge.wait_with_output()?;
    drop(input);
    let output = String::from_utf8_lossy(&result.stdout);
    let error = String::from_utf8_lossy(&result.stderr);
    assert_eq!(result.status.code(), Some(1025), "{output} {error}");
    assert!(!output.contains("\x1b[6n"), "{output}");
    assert!(output.contains("conpty-confirmed"), "{output}");
    assert!(!output.contains("child-attached"), "{output}");
    assert!(output.contains("117") && output.contains("37"), "{output}");
    Ok(())
}

fn interactive_fixture() -> io::Result<()> {
    // Bound this fixture independently in case stdin is never delivered.
    thread::spawn(|| {
        thread::sleep(Duration::from_secs(5));
        process::exit(89);
    });
    assert!(io::stdin().is_terminal());
    assert!(io::stdout().is_terminal());
    assert!(io::stderr().is_terminal());
    assert_eq!(fs::read_to_string("marker")?, "fixture");
    assert_eq!(env::var("IEVOLVE_CONPTY_FIXTURE").as_deref(), Ok("yes"));
    let path = if Path::new("with_path").exists() {
        Some(env::current_dir()?.into_os_string())
    } else {
        None
    };
    assert_eq!(env::var_os("PATH"), path);
    assert!(env::var_os("IEVOLVE_PTY_PATH").is_none());
    assert!(env::var_os("USERPROFILE").is_none());
    let root = env::var_os("SystemRoot").ok_or(io::ErrorKind::NotFound)?;
    let status = Command::new(Path::new(&root).join("System32/mode.com"))
        .arg("con")
        .status()?;
    assert!(status.success());
    let mut spec = ievolve_process::ProcessSpec::new(env::current_exe()?, env::current_dir()?);
    spec.env.insert("IEVOLVE_PIPE_FIXTURE".into(), "yes".into());
    spec.args = ["--exact", "real_conpty"].map(Into::into).to_vec();
    let report = ievolve_process::Process::spawn(spec)?.wait()?;
    assert_eq!(report.outcome, ievolve_process::Outcome::Exited(0));
    fs::write("ready", b"")?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    assert_eq!(line.trim_end(), "terminal input");
    println!("conpty-confirmed");
    io::stdout().flush()?;
    process::exit(1025)
}

#[test]
fn rejects_invalid_dimensions_and_programs() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let invalid = dir.path().join("invalid.com");
    fs::write(&invalid, b"")?;
    for (args, exe) in [
        (["0", "24"], env::current_exe()?),
        (["80", "32768"], env::current_exe()?),
        (["80", "24"], "missing.exe".into()),
        (["80", "24"], invalid),
    ] {
        let result = Command::new(HELPER)
            .env_clear()
            .current_dir(dir.path())
            .args(args)
            .arg(exe)
            .args(["--list", "private-argument"])
            .output()?;
        assert_eq!(result.status.code(), Some(2));
        assert!(!String::from_utf8_lossy(&result.stderr).contains("private-argument"));
    }
    Ok(())
}
