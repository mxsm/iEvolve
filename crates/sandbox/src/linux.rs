//! Linux has the only Python bridge. All processes enter a fresh Bubblewrap namespace.
use super::*;
use ievolve_process::ProcessSpec;
use std::time::Instant;

pub(super) const HOST: &str = concat!(
    include_str!("proxy.py"),
    "\n",
    include_str!("writable.py"),
    "\n",
    include_str!("host.py")
);
// These become arguments of the fixed bridge. Allow only plain characters.
pub(super) fn tool_path(path: &str) -> bool {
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

pub(super) fn environment() -> ProcessSpec {
    let mut spec = ProcessSpec::new("/usr/bin/env", "/tmp");
    spec.args
        .extend(["PATH=/usr/bin:/bin", "HOME=/nonexistent"].map(std::ffi::OsString::from));
    spec
}

pub(super) fn launcher(mode: &str, tools: &[String]) -> io::Result<ProcessSpec> {
    if tools.len() > MAX_TOOLS || !tools.iter().all(|path| tool_path(path)) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut spec = environment();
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

pub(super) fn launch(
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

pub(super) fn start_process(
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

pub(super) fn started(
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

pub fn self_check() -> io::Result<()> {
    let result = Process::spawn(launcher("check", &[])?)?.wait()?;
    if result.outcome != Outcome::Exited(0) || result.output != b"IEVOLVE-CHECKED\n" {
        return Err(unavailable());
    }
    Ok(())
}
