//! Run local PowerShell through the same bounded tree supervisor as other tools.
mod lease;
mod staging;
#[cfg(test)]
mod tests;

use super::{MAX_OUTPUT, TRUNCATED, Update, check, unavailable, wait_for};
use ievolve_process::{Outcome, Process, ProcessSpec};

pub(super) use staging::Stage;
pub use staging::ToolPins;
use staging::{absolute, text};
use std::{
    env, io,
    path::Path,
    time::{Duration, Instant},
};

type Files = Vec<(String, String)>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Workspace {
    CollectText,
    Discard,
}

fn request(
    stage: &Stage,
    command: &str,
    tools: &[String],
    timeout: Duration,
) -> io::Result<ProcessSpec> {
    if command.trim().is_empty() || command.len() > 32 * 1024 || command.contains('\0') {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let windows = absolute(&env::var_os("SystemRoot").ok_or_else(unavailable)?)?;
    let system = windows.join("System32");
    let shell = system.join(r"WindowsPowerShell\v1.0\powershell.exe");
    let mut spec = ProcessSpec::new(shell, &stage.work);
    let script = format!(
        "$ProgressPreference='SilentlyContinue'; \
         [Console]::OutputEncoding=[Text.UTF8Encoding]::new(); \
         if ((Get-Location).ProviderPath -ne [Environment]::CurrentDirectory) {{ throw 'Cannot enter the command workspace' }}; \
         trap [System.Management.Automation.CommandNotFoundException] {{ [Console]::Error.WriteLine('Command not found.'); exit 127 }}; \
         {command}"
    );
    spec.args.extend(
        [
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &script,
        ]
        .map(Into::into),
    );
    spec.timeout = timeout;
    spec.output_limit = MAX_OUTPUT;
    let mut paths = Vec::new();
    for root in staging::tools(tools)? {
        let bin = root.join("bin");
        if bin.is_dir() {
            paths.push(bin);
        }
        paths.push(root);
    }
    paths.push(system.clone());
    paths.push(system.join(r"WindowsPowerShell\v1.0"));
    spec.env.insert(
        "PATH".into(),
        env::join_paths(paths).map_err(|_| unavailable())?,
    );
    spec.env
        .insert("PATHEXT".into(), ".COM;.EXE;.BAT;.CMD".into());
    spec.env
        .insert("ComSpec".into(), system.join("cmd.exe").into());
    spec.env.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
    spec.env.insert("GIT_CONFIG_GLOBAL".into(), "NUL".into());
    for name in [
        "USERPROFILE",
        "HOME",
        "TEMP",
        "TMP",
        "APPDATA",
        "LOCALAPPDATA",
        "CARGO_HOME",
    ] {
        spec.env.insert(name.into(), stage.scratch.clone().into());
    }
    Ok(spec)
}

fn start(spec: ProcessSpec, keep_stdin: bool) -> io::Result<Process> {
    let mut process = Process::spawn(spec)?;
    if !keep_stdin {
        process.close_input();
    }
    Ok(process)
}

// Use a separate PowerShell process to check for alternate data streams.
// Only validated file names go in the manifest.
fn verify_streams(
    stage: &Stage,
    files: &Files,
    budget: Duration,
    cancelled: &impl Fn() -> bool,
) -> io::Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    if budget.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let names = files
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let control = Stage::new(&vec![("names".into(), names)], cancelled)?;
    let script = r#"$ErrorActionPreference='Stop'
foreach ($name in [IO.File]::ReadAllLines("names")) {
    $path = [IO.Path]::Combine($env:IEVOLVE_RESULTS,$name)
    $streams = @(Get-Item -Force -LiteralPath $path -Stream *)
    if ($streams.Length -ne 1 -or $streams[0].Stream -ne ':$DATA') { exit 2 }
}
[Console]::Write('verified')"#;
    let mut spec = request(&control, script, &[], budget)?;
    spec.env
        .insert("IEVOLVE_RESULTS".into(), stage.work.clone().into());
    check(cancelled)?;
    let process = start(spec, false)?;
    wait_for(&process, cancelled)?;
    let report = process.wait()?;
    control.close()?;
    if report.outcome != Outcome::Exited(0) || report.output != b"verified" {
        return Err(unavailable());
    }
    Ok(())
}

pub fn unusable_tools(tools: &[String]) -> io::Result<Vec<String>> {
    if tools.len() > super::MAX_TOOLS {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(tools
        .iter()
        .filter(|name| staging::tool(name).is_err())
        .cloned()
        .collect())
}

fn disjoint_project<'a>(
    project: &Path,
    grants: impl Iterator<Item = &'a String>,
) -> io::Result<String> {
    let project = text(&project.canonicalize()?)?;
    let normal = project.strip_prefix(r"\\?\").unwrap_or(&project);
    let root = absolute(normal.as_ref())?;
    let lower = text(&root)?.to_lowercase();
    for grant in grants {
        let grant = grant.to_lowercase();
        if Path::new(&grant).starts_with(&lower) || Path::new(&lower).starts_with(&grant) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    text(&root)
}

pub(super) fn project_ready(project: &Path, tools: &[String]) -> io::Result<()> {
    let system = absolute(&env::var_os("SystemRoot").ok_or_else(unavailable)?)?;
    let local = absolute(&env::var_os("LOCALAPPDATA").ok_or_else(unavailable)?)?;
    let roots = [
        text(&system.join("System32"))?,
        text(&local.join(lease::CACHE))?,
    ];
    disjoint_project(project, tools.iter().chain(&roots)).map(drop)
}

pub(super) fn spawn(
    files: Files,
    command: &str,
    background: bool,
    tools: &[String],
    cancelled: &impl Fn() -> bool,
    project: Option<&Path>,
) -> io::Result<super::Job> {
    if let Some(project) = project {
        project_ready(project, tools)?;
    }
    check(cancelled)?;
    let stage = Stage::new(&files, cancelled)?;
    let spec = request(&stage, command, tools, Duration::from_secs(60))?;
    check(cancelled)?;
    let process = start(spec, background)?;
    Ok(super::Job {
        process: Some(process),
        stage: Some(stage),
        background,
        offset: 0,
        remaining: Some(MAX_OUTPUT - TRUNCATED.len()),
        status: None,
    })
}

/// The caller supplies a filtered project snapshot, never a host mount.
pub fn run(
    files: Files,
    command: &str,
    mode: Workspace,
    timeout: Duration,
    tools: &[String],
    cancelled: impl Fn() -> bool,
) -> io::Result<(Update, Files)> {
    run_scoped(files, command, mode, timeout, tools, cancelled, None)
}

pub(super) fn run_scoped(
    files: Files,
    command: &str,
    mode: Workspace,
    timeout: Duration,
    tools: &[String],
    cancelled: impl Fn() -> bool,
    project: Option<&Path>,
) -> io::Result<(Update, Files)> {
    check(&cancelled)?;
    if timeout.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let start_time = Instant::now();
    if let Some(project) = project {
        project_ready(project, tools)?;
    }
    check(&cancelled)?;
    let stage = Stage::new(&files, &cancelled)?;
    let remaining = timeout.saturating_sub(start_time.elapsed());
    if remaining.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let spec = request(&stage, command, tools, remaining)?;
    check(&cancelled)?;
    let process = start(spec, false)?;
    wait_for(&process, &cancelled)?;
    let report = process.wait()?;
    check(&cancelled)?;
    let mut output = String::from_utf8_lossy(&report.output).into_owned();
    let notice = if report.outcome == Outcome::TimedOut {
        "\n[Stopped at the time limit.]"
    } else {
        ""
    };
    let limit = MAX_OUTPUT - TRUNCATED.len() - notice.len();
    if output.len() > limit || report.total > report.output.len() as u64 {
        output.truncate(output.floor_char_boundary(limit));
        output.push_str(TRUNCATED);
    }
    let mut unsupported = false;
    let mut changes = Vec::new();
    let status = match report.outcome {
        Outcome::TimedOut => {
            output.push_str(notice);
            124
        }
        Outcome::Exited(code) => {
            if mode == Workspace::CollectText {
                match stage.changes(
                    &files,
                    timeout.saturating_sub(start_time.elapsed()),
                    &cancelled,
                ) {
                    Ok(proposed) => changes = proposed,
                    Err(_) => unsupported = true,
                }
            }
            code
        }
        _ => return Err(unavailable()),
    };
    stage.close()?;
    check(&cancelled)?;
    Ok((
        Update {
            output,
            status: Some(status),
            unsupported,
        },
        changes,
    ))
}
