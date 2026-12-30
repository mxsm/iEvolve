//! Each command gets a fresh Bubblewrap namespace and private project snapshot.
mod assessment;
pub use assessment::{Assessment, Fault, assess};
mod proxy;
mod stdio;
pub use stdio::Stdio;
mod agent;
pub use agent::{Agent, Frame};
mod snapshot;
#[cfg(windows)]
pub mod windows;
mod writable;

pub use writable::{run_bounded, run_cancellable, run_hook, run_proxied, run_writable};

use ievolve_process::{Outcome, Process, ProcessSpec};
use std::{
    io,
    path::Path,
    thread,
    time::{Duration, Instant},
};

const START: &[u8] = b"IEVOLVE-START\n";
const HOST: &str = concat!(
    include_str!("proxy.py"),
    "\n",
    include_str!("writable.py"),
    "\n",
    include_str!("host.py")
);
const MAX_OUTPUT: usize = 64 * 1024;
const TRUNCATED: &str = "\n[truncated]\n";
const POLL: Duration = Duration::from_millis(10);

pub struct Job {
    process: Option<Process>,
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

// These become arguments of the fixed bridge. Allow only plain characters.
fn tool_path(path: &str) -> bool {
    path.len() <= 512
        && path.strip_prefix('/').is_some_and(|rest| {
            rest.split('/').all(|part| {
                !matches!(part, "" | "." | "..")
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._+@-".contains(&b))
            })
        })
}

/// Return the folders that must not be mounted. Links and permissions can only
/// be checked on the Linux side, where the commands run.
pub fn unusable_tools(tools: &[String]) -> io::Result<Vec<String>> {
    if tools.len() > MAX_TOOLS {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let (plain, mut refused): (Vec<_>, Vec<_>) =
        tools.iter().cloned().partition(|path| tool_path(path));
    let report = Process::spawn(launcher("tools", &plain)?)?.wait()?;
    let output = String::from_utf8(report.output).map_err(|_| unavailable())?;
    let rest = output
        .strip_prefix("IEVOLVE-TOOLS\n")
        .filter(|_| report.outcome == Outcome::Exited(0))
        .ok_or_else(unavailable)?;
    refused.extend(rest.lines().filter(|s| !s.is_empty()).map(str::to_owned));
    Ok(refused)
}

fn environment() -> io::Result<ProcessSpec> {
    #[cfg(windows)]
    let mut spec = {
        let system =
            std::path::PathBuf::from(std::env::var_os("SystemRoot").ok_or_else(unavailable)?)
                .join("System32");
        let mut spec = ProcessSpec::new(system.join("wsl.exe"), system);
        spec.args
            .extend(["--cd", "/tmp", "--exec", "/usr/bin/env", "-i"].map(std::ffi::OsString::from));
        spec
    };
    #[cfg(not(windows))]
    let mut spec = ProcessSpec::new("/usr/bin/env", "/tmp");
    spec.args
        .extend(["PATH=/usr/bin:/bin", "HOME=/nonexistent"].map(std::ffi::OsString::from));
    Ok(spec)
}

fn launcher(mode: &str, tools: &[String]) -> io::Result<ProcessSpec> {
    if tools.len() > MAX_TOOLS || !tools.iter().all(|path| tool_path(path)) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut spec = environment()?;
    spec.args.extend(
        [
            "/usr/bin/python3",
            "-I",
            "-S",
            "-B",
            "-u",
            "-c",
            if mode == "agent" { agent::BRIDGE } else { HOST },
            mode,
        ]
        .map(std::ffi::OsString::from),
    );
    spec.args.extend(tools.iter().map(Into::into));
    spec.stdout_only = true;
    spec.output_limit = MAX_OUTPUT - TRUNCATED.len() + START.len();
    Ok(spec)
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

/// Check for interruption while transferring the snapshot and waiting for
/// Bubblewrap to confirm that the command is inside its private namespace.
pub fn spawn_cancellable(
    files: Vec<(String, String)>,
    command: &str,
    background: bool,
    tools: &[String],
    cancelled: impl Fn() -> bool,
) -> io::Result<Job> {
    check(&cancelled)?;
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

fn launch(
    spec: ProcessSpec,
    files: Vec<(String, String)>,
    command: &str,
    background: bool,
    cancelled: &impl Fn() -> bool,
) -> io::Result<Job> {
    started(
        start_process(spec, files, command, background, None, None, cancelled)?,
        background,
        0,
        cancelled,
    )
}

fn start_process(
    spec: ProcessSpec,
    files: Vec<(String, String)>,
    command: &str,
    background: bool,
    limit: Option<u64>,
    hook_input: Option<&str>,
    cancelled: &impl Fn() -> bool,
) -> io::Result<Process> {
    if command.trim().is_empty() || command.len() > 32 * 1024 || command.contains('\0') {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    snapshot::validate(&files)?;
    let mut input = match hook_input {
        Some(data) => serde_json::to_vec(&(command, background, files, limit, data)),
        None => serde_json::to_vec(&(command, background, files, limit)),
    }
    .map_err(|_| unavailable())?;
    input.push(b'\n');
    check(cancelled)?;
    let process = Process::spawn(spec).map_err(|_| unavailable())?;
    for chunk in input.chunks(64 * 1024) {
        check(cancelled)?;
        process.send(chunk).map_err(|_| unavailable())?;
    }
    Ok(process)
}

fn started(
    process: Process,
    background: bool,
    offset: usize,
    cancelled: &impl Fn() -> bool,
) -> io::Result<Job> {
    let start = Instant::now();
    loop {
        check(cancelled)?;
        let finished = process.is_finished();
        let prefix = process.output_since(offset)?;
        if prefix.starts_with(START) {
            return Ok(Job {
                process: Some(process),
                background,
                offset: offset + START.len(),
                remaining: Some(MAX_OUTPUT - TRUNCATED.len()),
                status: None,
            });
        }
        if !START.starts_with(&prefix) || finished || start.elapsed() >= Duration::from_secs(20) {
            return Err(unavailable());
        }
        thread::sleep(POLL);
    }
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
        // Close the keepalive pipe. The bridge kills and waits for Bubblewrap.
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

pub fn self_check() -> io::Result<()> {
    let result = Process::spawn(launcher("check", &[])?)?.wait()?;
    if result.outcome != Outcome::Exited(0) || result.output != b"IEVOLVE-CHECKED\n" {
        return Err(unavailable());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
