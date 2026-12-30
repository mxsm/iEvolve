//! Process supervision. This layer alone does not isolate untrusted commands.

#[cfg(windows)]
mod launcher;

use std::{collections::BTreeMap, ffi::OsString, io, path::PathBuf, time::Duration};

pub struct ProcessSpec {
    pub program: PathBuf,
    pub cwd: PathBuf,
    pub args: Vec<OsString>,
    pub env: BTreeMap<OsString, OsString>,
    pub timeout: Duration,
    pub pty: Option<(u16, u16)>,
    pub output_limit: usize,
    /// Discard launcher diagnostics on the separate stderr pipe.
    pub stdout_only: bool,
}

impl ProcessSpec {
    pub fn new(program: impl Into<PathBuf>, cwd: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            cwd: cwd.into(),
            args: vec![],
            env: BTreeMap::new(),
            timeout: Duration::from_secs(60),
            pty: None,
            output_limit: 64 * 1024,
            stdout_only: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Exited(i32),
    Signalled,
    Cancelled,
    TimedOut,
}

#[derive(Debug)]
pub struct Report {
    pub outcome: Outcome,
    pub output: Vec<u8>,
    pub total: u64,
}

#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
#[cfg(unix)]
#[path = "unix.rs"]
mod platform;

use std::{
    io::{Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Instant,
};

type Input = Box<dyn Write + Send>;
type Output = Box<dyn Read + Send>;

struct Running {
    tree: platform::Tree,
    input: Input,
    outputs: Vec<Output>,
}

#[cfg(any(windows, target_os = "linux"))]
fn helper() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let mut dir = exe
        .parent()
        .ok_or_else(|| io::Error::other("no executable directory"))?;
    // Cargo puts integration tests one level below the companion executable.
    if dir.ends_with("deps") {
        dir = dir
            .parent()
            .ok_or_else(|| io::Error::other("no target directory"))?;
    }
    Ok(dir.join(format!("ievolve-host{}", std::env::consts::EXE_SUFFIX)))
}

fn missing_pipe() -> io::Error {
    io::Error::other("missing child pipe")
}

#[derive(Clone)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Default)]
struct Capture {
    output: Vec<u8>,
    total: u64,
}

impl Capture {
    fn drain(&mut self, bytes: &[u8], limit: usize) {
        self.total = self.total.saturating_add(bytes.len() as u64);
        let keep = bytes.len().min(limit.saturating_sub(self.output.len()));
        self.output.extend_from_slice(&bytes[..keep]);
    }
}

pub struct Process {
    pty: bool,
    input: Option<Mutex<Input>>,
    worker: Option<JoinHandle<io::Result<Outcome>>>,
    readers: Vec<JoinHandle<io::Result<()>>>,
    capture: Arc<Mutex<Capture>>,
    cancellation: Cancellation,
}

fn supervise(
    mut tree: platform::Tree,
    cancel: Cancellation,
    start: Instant,
    timeout: Duration,
) -> io::Result<Outcome> {
    let reason = loop {
        if tree.leader_done()? {
            break None;
        }
        if cancel.is_cancelled() {
            break Some(Outcome::Cancelled);
        }
        if start.elapsed() >= timeout {
            break Some(Outcome::TimedOut);
        }
        thread::sleep(Duration::from_millis(5));
    };
    let status = tree.finish()?;
    Ok(reason.unwrap_or_else(|| status.code().map_or(Outcome::Signalled, Outcome::Exited)))
}

fn drain(
    mut reader: Output,
    capture: Arc<Mutex<Capture>>,
    limit: usize,
    pty: bool,
) -> io::Result<()> {
    let mut buffer = [0; 16 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(n) => capture
                .lock()
                .map_err(|_| io::Error::other("capture failed"))?
                .drain(&buffer[..n], limit),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) if pty && (err.kind() == io::ErrorKind::BrokenPipe || pty_end(&err)) => {
                return Ok(());
            }
            Err(err) => return Err(err),
        }
    }
}

#[cfg(unix)]
fn pty_end(e: &io::Error) -> bool {
    e.raw_os_error() == Some(nix::errno::Errno::EIO as i32)
}
#[cfg(windows)]
fn pty_end(_: &io::Error) -> bool {
    false
}

fn join<T>(worker: JoinHandle<io::Result<T>>) -> io::Result<T> {
    worker
        .join()
        .map_err(|_| io::Error::other("process worker panicked"))?
}

impl Process {
    /// Check completion without closing an interactive pipe.
    pub fn is_finished(&self) -> bool {
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
            && self.readers.iter().all(JoinHandle::is_finished)
    }

    /// Non-consuming byte offset within the bounded capture.
    pub fn output_since(&self, offset: usize) -> io::Result<Vec<u8>> {
        let capture = self
            .capture
            .lock()
            .map_err(|_| io::Error::other("capture failed"))?;
        Ok(capture.output.get(offset..).unwrap_or_default().to_vec())
    }

    /// Start with a clean environment and an absolute executable and working directory.
    /// stdout and stderr share one byte limit. Excess data is drained and counted.
    pub fn spawn(spec: ProcessSpec) -> io::Result<Self> {
        if !spec.program.is_absolute()
            || !spec.cwd.is_absolute()
            || spec
                .pty
                .is_some_and(|(w, h)| w == 0 || h == 0 || w > 32767 || h > 32767)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid process specification",
            ));
        }
        let start = Instant::now();
        let limit = spec.output_limit;
        let timeout = spec.timeout;
        let pty = spec.pty.is_some();
        let stdout_only = spec.stdout_only;
        let Running {
            tree,
            input,
            outputs,
        } = platform::spawn(spec)?;
        Self::capture(
            Some(input),
            outputs,
            limit,
            stdout_only,
            pty,
            move |cancel| supervise(tree, cancel, start, timeout),
        )
    }

    /// Adopt a job that a native sandbox has already started. The supervisor
    /// owns termination and reaping; a second process must never be launched.
    #[cfg(windows)]
    pub fn from_pipes(
        input: Option<Box<dyn Write + Send>>,
        outputs: Vec<Box<dyn Read + Send>>,
        limit: usize,
        stdout_only: bool,
        run: impl FnOnce(Cancellation) -> io::Result<Outcome> + Send + 'static,
    ) -> io::Result<Self> {
        Self::capture(input, outputs, limit, stdout_only, false, run)
    }

    fn capture(
        input: Option<Input>,
        outputs: Vec<Output>,
        limit: usize,
        stdout_only: bool,
        pty: bool,
        run: impl FnOnce(Cancellation) -> io::Result<Outcome> + Send + 'static,
    ) -> io::Result<Self> {
        let cancellation = Cancellation(Arc::new(AtomicBool::new(false)));
        let capture = Arc::new(Mutex::new(Capture::default()));
        let mut readers = Vec::new();
        for (index, mut reader) in outputs.into_iter().enumerate() {
            if stdout_only && index != 0 {
                readers.push(
                    thread::Builder::new()
                        .spawn(move || io::copy(&mut reader, &mut io::sink()).map(|_| ()))?,
                );
                continue;
            }
            let sink = Arc::clone(&capture);
            readers.push(thread::Builder::new().spawn(move || drain(reader, sink, limit, pty))?);
        }
        let cancel = cancellation.clone();
        let worker = thread::Builder::new().spawn(move || run(cancel))?;
        Ok(Self {
            pty,
            input: input.map(Mutex::new),
            worker: Some(worker),
            readers,
            capture,
            cancellation,
        })
    }

    pub fn cancellation(&self) -> Cancellation {
        self.cancellation.clone()
    }
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }
    pub fn send(&self, input: &[u8]) -> io::Result<()> {
        let mut pipe = self
            .input
            .as_ref()
            .ok_or_else(missing_pipe)?
            .lock()
            .map_err(|_| missing_pipe())?;
        pipe.write_all(input)?;
        pipe.flush()
    }

    /// Close pipe input, reap the tree and drain output. Keep PTY input open
    /// because closing the Windows terminal would also terminate its clients.
    pub fn wait(mut self) -> io::Result<Report> {
        if !self.pty {
            self.input.take();
        }
        let outcome = join(self.worker.take().ok_or_else(missing_pipe)?)?;
        for reader in self.readers.drain(..) {
            join(reader)?;
        }
        let mut capture = self
            .capture
            .lock()
            .map_err(|_| io::Error::other("capture failed"))?;
        Ok(Report {
            outcome,
            output: std::mem::take(&mut capture.output),
            total: capture.total,
        })
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.cancel();
        self.input.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        for reader in self.readers.drain(..) {
            let _ = reader.join();
        }
    }
}
