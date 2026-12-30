//! Select exactly one command backend at build time. No fallback to a host shell.
mod assessment;
pub use assessment::{Assessment, Fault, assess};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::{launch, launcher, start_process, started};
#[cfg(target_os = "linux")]
pub use linux::{self_check, unusable_tools};
#[cfg(target_os = "linux")]
mod proxy;
mod stdio;
pub use stdio::Stdio;
mod agent;
pub use agent::{Agent, Frame};
mod snapshot;
pub use snapshot::SnapshotStats;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{ToolPins, self_check, unusable_tools};
mod writable;

pub use writable::{run_bounded, run_cancellable, run_hook, run_proxied, run_writable};

use ievolve_process::{Outcome, Process};
use std::{io, path::Path, thread, time::Duration};

const START: &[u8] = b"IEVOLVE-START\n";
const MAX_OUTPUT: usize = 64 * 1024;
const TRUNCATED: &str = "\n[truncated]\n";
const POLL: Duration = Duration::from_millis(10);

pub struct Job {
    process: Option<Process>,
    // Drop the process and reap its children before releasing their files.
    #[cfg(windows)]
    stage: Option<windows::Stage>,
    background: bool,
    offset: usize,
    remaining: Option<usize>,
    status: Option<i32>,
}

#[derive(Debug)]
pub struct Update {
    pub output: String,
    pub status: Option<i32>,
    /// The command ran, but its file changes cannot be published. No change
    /// is returned in that case.
    pub unsupported: bool,
}

fn unavailable() -> io::Error {
    io::Error::other("command sandbox unavailable")
}

const MAX_TOOLS: usize = 16;

#[cfg(not(any(windows, target_os = "linux")))]
pub fn self_check() -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn unusable_tools(_tools: &[String]) -> io::Result<Vec<String>> {
    Err(io::ErrorKind::Unsupported.into())
}

/// The HTTP broker, stdio bridge and external-agent protocols require Linux.
pub const HAS_LINUX_BRIDGE: bool = cfg!(target_os = "linux");

/// Bind a command to its original project. Only a filtered copy is made
/// available. Windows must also deny access via ambient filesystem ACLs.
pub struct ProjectSandbox<'a> {
    project: &'a Path,
    tools: &'a [String],
}

impl<'a> ProjectSandbox<'a> {
    pub fn new(project: &'a Path, tools: &'a [String]) -> Self {
        Self { project, tools }
    }

    /// Check known path conflicts without copying any project data.
    /// Always validate the actual paths again when building the request.
    pub fn check_paths(&self) -> io::Result<()> {
        #[cfg(windows)]
        return windows::project_ready(self.project, self.tools);
        #[cfg(not(windows))]
        Ok(())
    }

    pub fn spawn(
        self,
        files: Vec<(String, String)>,
        command: &str,
        background: bool,
        cancelled: impl Fn() -> bool,
    ) -> io::Result<Job> {
        check(&cancelled)?;
        #[cfg(windows)]
        {
            windows::spawn(
                files,
                command,
                background,
                self.tools,
                &cancelled,
                Some(self.project),
            )
        }
        #[cfg(not(windows))]
        {
            let _ = self.project;
            spawn_cancellable(files, command, background, self.tools, cancelled)
        }
    }

    pub fn run(
        self,
        files: Vec<(String, String)>,
        command: &str,
        collect: bool,
        remaining: Duration,
        cancelled: impl Fn() -> bool,
    ) -> io::Result<(Update, Vec<(String, String)>)> {
        #[cfg(windows)]
        {
            let mode = if collect {
                windows::Workspace::CollectText
            } else {
                windows::Workspace::Discard
            };
            windows::run_scoped(
                files,
                command,
                mode,
                writable::time_limit(collect, remaining),
                self.tools,
                cancelled,
                Some(self.project),
            )
        }
        #[cfg(not(windows))]
        {
            run_cancellable(files, command, collect, remaining, self.tools, cancelled)
        }
    }
}

/// Only pass a filtered, private snapshot of ordinary project text files.
pub fn spawn(snapshot: &Path, command: &str, background: bool) -> io::Result<Job> {
    spawn_files(
        snapshot::collect(snapshot).map_err(|_| unavailable())?,
        command,
        background,
    )
}

/// Names are project-relative paths. The caller supplies only authorized,
/// filtered UTF-8 text. No original workspace directory enters the sandbox.
pub fn spawn_files(
    files: Vec<(String, String)>,
    command: &str,
    background: bool,
) -> io::Result<Job> {
    spawn_cancellable(files, command, background, &[], || false)
}

/// Check for interruption while preparing the private workspace and launching.
pub fn spawn_cancellable(
    files: Vec<(String, String)>,
    command: &str,
    background: bool,
    tools: &[String],
    cancelled: impl Fn() -> bool,
) -> io::Result<Job> {
    check(&cancelled)?;
    #[cfg(windows)]
    {
        windows::spawn(files, command, background, tools, &cancelled, None)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (files, command, background, tools);
        Err(io::ErrorKind::Unsupported.into())
    }
    #[cfg(target_os = "linux")]
    launch(
        launcher("run", tools)?,
        files,
        command,
        background,
        &cancelled,
    )
}

fn check(cancelled: &impl Fn() -> bool) -> io::Result<()> {
    if cancelled() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    Ok(())
}

fn wait_for(process: &Process, cancelled: &impl Fn() -> bool) -> io::Result<()> {
    // Returning early drops the owned Process. Drop closes the bridge's
    // keepalive, cancels the tree and joins the local supervision workers.
    while !process.is_finished() {
        check(cancelled)?;
        thread::sleep(POLL);
    }
    check(cancelled)
}

impl Job {
    /// Inspect liveness without advancing the output cursor.
    pub fn is_finished(&self) -> bool {
        self.process.as_ref().is_none_or(Process::is_finished)
    }

    // Invalid bytes expand to replacement characters. Apply the shared cap
    // after decoding as well, including the truncation notice exactly once.
    fn output(&mut self, bytes: &[u8], truncated: bool) -> String {
        let Some(remaining) = self.remaining else {
            return String::new();
        };
        let mut text = String::from_utf8_lossy(bytes).into_owned();
        if truncated || text.len() > remaining {
            text.truncate(text.floor_char_boundary(remaining));
            text.push_str(TRUNCATED);
            self.remaining = None;
        } else {
            self.remaining = Some(remaining - text.len());
        }
        text
    }

    pub fn poll(&mut self) -> io::Result<Update> {
        let Some(process) = &self.process else {
            return Ok(Update {
                output: String::new(),
                status: self.status,
                unsupported: false,
            });
        };
        if process.is_finished() {
            return self.finish();
        }
        let bytes = process.output_since(self.offset)?;
        let end = match std::str::from_utf8(&bytes) {
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            _ => bytes.len(),
        };
        self.offset += end;
        Ok(Update {
            output: self.output(&bytes[..end], false),
            status: None,
            unsupported: false,
        })
    }

    pub fn send(&mut self, input: &str) -> io::Result<()> {
        if !self.background || input.len() > 4096 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.process
            .as_ref()
            .ok_or_else(unavailable)?
            .send(input.as_bytes())
    }

    pub fn stop(mut self) -> io::Result<Update> {
        // The Linux bridge uses EOF. MXC owns an independent process tree.
        #[cfg(windows)]
        if let Some(process) = &self.process {
            process.cancel();
        }
        self.finish()
    }

    pub fn wait(self) -> io::Result<Update> {
        self.wait_cancellable(|| false)
    }

    pub fn wait_cancellable(mut self, cancelled: impl Fn() -> bool) -> io::Result<Update> {
        if let Some(process) = &self.process {
            wait_for(process, &cancelled)?;
        }
        self.finish()
    }

    fn finish(&mut self) -> io::Result<Update> {
        let Some(process) = self.process.take() else {
            return self.poll();
        };
        let report = process.wait()?;
        #[cfg(windows)]
        if let Some(stage) = self.stage.take() {
            stage.close()?;
        }
        self.status = Some(match report.outcome {
            Outcome::Exited(code) => code,
            Outcome::TimedOut => 124,
            Outcome::Cancelled => 130,
            Outcome::Signalled => 137,
        });
        let mut output = self.output(
            &report.output[self.offset..],
            report.total > report.output.len() as u64,
        );
        const STOPPED: &str = "\n[Stopped at the time limit.]";
        if report.outcome == Outcome::TimedOut && self.remaining >= Some(STOPPED.len()) {
            output.push_str(STOPPED);
        }
        Ok(Update {
            output,
            status: self.status,
            unsupported: false,
        })
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
