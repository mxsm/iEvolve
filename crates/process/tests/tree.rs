use std::{
    env,
    fs::{self, File, TryLockError},
    io::{self, IsTerminal},
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use ievolve_process::{Outcome, Process, ProcessSpec};

const DEPTH: &str = "IEVOLVE_TEST_TREE_DEPTH";
const ROOT: &str = "IEVOLVE_TEST_TREE_ROOT";
const WORKER: [&str; 3] = ["--exact", "normal_exit_ends_the_tree", "--nocapture"];
const GENERATIONS: u8 = 3;

// Workers run the same integration test executable. No shell, PID reuse or
// system-wide process enumeration is involved in checking liveness.
fn worker(depth: u8) -> io::Result<()> {
    let root = env::var_os(ROOT).ok_or_else(|| io::Error::other("missing fixture root"))?;
    assert!(env::current_dir()?.canonicalize()? == fs::canonicalize(root)?);
    assert!(depth < GENERATIONS);
    if depth == 0 {
        assert_eq!(
            io::stdout().is_terminal(),
            env::var_os("IEVOLVE_TREE_PTY").is_some()
        );
    }
    #[cfg(target_os = "linux")]
    if depth == 1 && Path::new("new-session").try_exists()? {
        // The next generation must also start outside the original process group.
        let session = nix::unistd::setsid()?;
        assert_eq!(session, nix::unistd::getpid());
        fs::write("session-ready", [])?;
    }
    let guard = File::create_new(format!("generation-{depth}"))?;
    guard.lock()?;
    // Keep the handle until OS process teardown, even after the test returns.
    std::mem::forget(guard);

    let child = if depth + 1 < GENERATIONS {
        Some(
            Command::new(env::current_exe()?)
                .args(WORKER)
                .env(DEPTH, (depth + 1).to_string())
                .spawn()?,
        )
    } else {
        None
    };

    // If supervision fails, every worker still has a finite lifetime.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) {
        if depth == 0 && Path::new("finish").try_exists()? {
            // The caller must terminate the two descendants we leave running.
            return Ok(());
        }
        thread::sleep(Duration::from_millis(15));
    }
    if let Some(mut child) = child {
        child.wait()?;
    }
    Err(io::Error::other("worker outlived the supervision deadline"))
}

fn wait_for_tree(dir: &Path, running: bool, timeout: Duration) -> io::Result<()> {
    let start = Instant::now();
    loop {
        let mut matched = 0;
        for depth in 0..GENERATIONS {
            let path = dir.join(format!("generation-{depth}"));
            if !path.try_exists()? {
                continue;
            }
            let guard = File::options().read(true).write(true).open(path)?;
            let locked = match guard.try_lock() {
                Ok(()) => false,
                Err(TryLockError::WouldBlock) => true,
                Err(TryLockError::Error(err)) => return Err(err),
            };
            if locked == running {
                matched += 1;
            }
        }
        if matched == GENERATIONS {
            return Ok(());
        }
        if start.elapsed() >= timeout {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("wanted running={running}, {matched} of {GENERATIONS} matched"),
            ));
        }
        thread::sleep(Duration::from_millis(10));
    }
}

enum End {
    Normal,
    Cancel,
    Timeout,
    Drop,
}

#[derive(Clone, Copy)]
enum Mode {
    Pipes,
    #[cfg(windows)]
    Pty,
    #[cfg(target_os = "linux")]
    NewSession,
}

fn exercise(end: End, mode: Mode) -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut spec = ProcessSpec::new(env::current_exe()?, dir.path());
    spec.args = WORKER.into_iter().map(Into::into).collect();
    spec.env.insert(DEPTH.into(), "0".into());
    spec.env.insert(ROOT.into(), dir.path().as_os_str().into());
    match mode {
        Mode::Pipes => {}
        #[cfg(windows)]
        Mode::Pty => {
            spec.pty = Some((80, 24));
            spec.env.insert("IEVOLVE_TREE_PTY".into(), "1".into());
        }
        #[cfg(target_os = "linux")]
        Mode::NewSession => fs::write(dir.path().join("new-session"), [])?,
    }
    spec.timeout = Duration::from_secs(if matches!(end, End::Timeout) { 5 } else { 20 });
    let start = Instant::now();
    let process = Process::spawn(spec)?;
    if let Err(error) = wait_for_tree(dir.path(), true, Duration::from_secs(8)) {
        process.cancel();
        let result = process.wait()?;
        panic!(
            "{error} ({:?}): {}",
            result.outcome,
            String::from_utf8_lossy(&result.output)
        );
    }
    #[cfg(target_os = "linux")]
    if matches!(mode, Mode::NewSession) {
        assert!(dir.path().join("session-ready").try_exists()?);
    }
    match end {
        End::Normal => {
            fs::write(dir.path().join("finish"), [])?;
            assert_eq!(process.wait()?.outcome, Outcome::Exited(0));
        }
        End::Cancel => {
            process.cancel();
            assert_eq!(process.wait()?.outcome, Outcome::Cancelled);
        }
        End::Timeout => assert_eq!(process.wait()?.outcome, Outcome::TimedOut),
        End::Drop => drop(process),
    }
    wait_for_tree(dir.path(), false, Duration::from_secs(3))?;
    // A worker reaching its own safety deadline must never count as a pass.
    assert!(start.elapsed() < Duration::from_secs(15));
    Ok(())
}

#[test]
fn normal_exit_ends_the_tree() -> io::Result<()> {
    if let Ok(depth) = env::var(DEPTH) {
        return worker(depth.parse().map_err(io::Error::other)?);
    }
    exercise(End::Normal, Mode::Pipes)
}

#[test]
fn cancel_ends_the_tree() -> io::Result<()> {
    exercise(End::Cancel, Mode::Pipes)
}

#[test]
fn timeout_ends_the_tree() -> io::Result<()> {
    exercise(End::Timeout, Mode::Pipes)
}

#[test]
fn drop_ends_the_tree() -> io::Result<()> {
    exercise(End::Drop, Mode::Pipes)
}

#[cfg(windows)]
mod windows_pty {
    use super::*;

    #[test]
    fn normal_exit_ends_the_tree() -> io::Result<()> {
        exercise(End::Normal, Mode::Pty)
    }

    #[test]
    fn cancel_ends_the_tree() -> io::Result<()> {
        exercise(End::Cancel, Mode::Pty)
    }

    #[test]
    fn timeout_ends_the_tree() -> io::Result<()> {
        exercise(End::Timeout, Mode::Pty)
    }

    #[test]
    fn drop_ends_the_tree() -> io::Result<()> {
        exercise(End::Drop, Mode::Pty)
    }
}

#[cfg(target_os = "linux")]
mod linux_session {
    use super::*;

    #[test]
    fn normal_exit_ends_the_tree() -> io::Result<()> {
        exercise(End::Normal, Mode::NewSession)
    }

    #[test]
    fn cancel_ends_the_tree() -> io::Result<()> {
        exercise(End::Cancel, Mode::NewSession)
    }

    #[test]
    fn timeout_ends_the_tree() -> io::Result<()> {
        exercise(End::Timeout, Mode::NewSession)
    }

    #[test]
    fn drop_ends_the_tree() -> io::Result<()> {
        exercise(End::Drop, Mode::NewSession)
    }
}
