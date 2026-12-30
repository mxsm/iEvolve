//! Offline commands run in a native Windows process container. There is no
//! host command path in this module, including when the SDK rejects a policy.
mod assessment;
mod lease;
mod staging;
#[cfg(test)]
mod tests;

use super::{MAX_OUTPUT, POLL, TRUNCATED, Update, check, unavailable, wait_for};
pub use assessment::{assess, self_check};
use ievolve_process::{Cancellation, Outcome, Process};
use mxc_sdk::{
    mxc_common::cmdline::{CommandLineContext, cmdline_from_argv_for_context},
    v1::{
        self, ContainerRequest, Containment, FilesystemPolicy, MxcProcess, NetworkAction,
        NetworkEgressPolicy, NetworkIngressPolicy, NetworkPolicy, UiPolicy, WaitResult,
        configs::{ProcessContainerConfig, ProcessContainerUi, ProcessContainerUiIsolation},
    },
};
pub(super) use staging::Stage;
pub use staging::ToolPins;
use staging::{absolute, text};
use std::{
    env, io,
    path::Path,
    thread,
    time::{Duration, Instant},
};

type Files = Vec<(String, String)>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Workspace {
    ReadOnly,
    CollectText,
    Discard,
}

fn powershell(command: &str, system: &Path) -> io::Result<String> {
    if command.trim().is_empty() || command.len() > 32 * 1024 || command.contains('\0') {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let shell = system.join(r"WindowsPowerShell\v1.0\powershell.exe");
    // Keep the whole script in one argument. Do not involve cmd.exe, PATH
    // lookup, a user profile script, or an extra command interpreter.
    // An unhandled missing executable must not look like a failing test.
    // Reserve the same status as sh. Explicit try/catch in the user's script
    // still runs first. Never infer the status from untrusted console output.
    let script = format!(
        "$ProgressPreference='SilentlyContinue'; \
         [Console]::OutputEncoding=[Text.UTF8Encoding]::new(); \
         if ((Get-Location).ProviderPath -ne [Environment]::CurrentDirectory) {{ throw 'Cannot enter the command workspace' }}; \
         trap [System.Management.Automation.CommandNotFoundException] {{ [Console]::Error.WriteLine('Command not found.'); exit 127 }}; \
         {command}"
    );
    let line = cmdline_from_argv_for_context(
        &[
            text(&shell)?,
            "-NoLogo".into(),
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            script,
        ],
        CommandLineContext::WindowsCreateProcess,
    )
    .map_err(|_| unavailable())?;
    if line.encode_utf16().count() >= 32767 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(line)
}

fn offline() -> NetworkPolicy {
    NetworkPolicy {
        egress: Some(NetworkEgressPolicy {
            default: Some(NetworkAction::Deny),
            ..Default::default()
        }),
        ingress: Some(NetworkIngressPolicy {
            default: Some(NetworkAction::Deny),
            host_loopback: Some(NetworkAction::Deny),
        }),
        runtime_config: None,
    }
}

fn request(
    stage: &Stage,
    mode: Workspace,
    command: &str,
    tools: &[String],
    timeout: Duration,
) -> io::Result<ContainerRequest> {
    let windows = absolute(&env::var_os("SystemRoot").ok_or_else(unavailable)?)?;
    let system = windows.join("System32");
    let work = text(&stage.work)?;
    let scratch = text(&stage.scratch)?;
    let mut roots = staging::tools(tools)?;
    let mut path = Vec::new();
    for root in &roots {
        let bin = root.join("bin");
        if bin.is_dir() {
            path.push(text(&bin)?);
        }
        path.push(text(root)?);
    }
    path.push(text(&system)?);
    roots.push(system.clone());
    let mut readonly_paths = roots
        .iter()
        .map(|p| text(p))
        .collect::<io::Result<Vec<_>>>()?;
    let mut readwrite_paths = vec![scratch.clone()];
    match mode {
        Workspace::ReadOnly => readonly_paths.push(work.clone()),
        Workspace::CollectText | Workspace::Discard => readwrite_paths.push(work.clone()),
    }
    let mut policy = ProcessContainerConfig::default();
    // Disabling Win32k altogether prevents Windows PowerShell and common
    // developer tools loading their DLLs. Keep handles and atoms job-local.
    let mut ui = ProcessContainerUi::default();
    ui.isolation = ProcessContainerUiIsolation::Container;
    policy.ui = Some(ui);
    let mut environment = vec![
        ("SystemRoot".into(), text(&windows)?),
        ("PATH".into(), path.join(";")),
        ("PATHEXT".into(), ".COM;.EXE;.BAT;.CMD".into()),
        ("ComSpec".into(), text(&system.join("cmd.exe"))?),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), "NUL".into()),
        ("CARGO_NET_OFFLINE".into(), "true".into()),
        ("npm_config_offline".into(), "true".into()),
    ];
    for name in [
        "USERPROFILE",
        "HOME",
        "TEMP",
        "TMP",
        "APPDATA",
        "LOCALAPPDATA",
        "CARGO_HOME",
    ] {
        environment.push((name.into(), scratch.clone()));
    }
    Ok(ContainerRequest {
        containment: Containment::ProcessContainer(policy),
        working_directory: Some(work),
        environment: Some(environment),
        inherit_default_environment: Some(false),
        timeout_ms: Some(u32::try_from(timeout.as_millis().max(1)).map_err(|_| unavailable())?),
        filesystem: Some(FilesystemPolicy {
            readwrite_paths,
            readonly_paths,
            denied_paths: stage.denied()?,
            ..Default::default()
        }),
        network: Some(offline()),
        ui: Some(UiPolicy {
            disable: false,
            ..UiPolicy::default()
        }),
        ..ContainerRequest::new(powershell(command, &system)?)
    })
}

fn supported(request: Option<&ContainerRequest>) -> bool {
    v1::probe(request).is_ok_and(|p| {
        p.error.is_none()
            && p.tier == Some("base-container")
            && p.probes.base_container_api_present
            && p.probes.base_container_supports_deny_paths
    })
}

fn supervise(mut child: MxcProcess, cancel: Cancellation, end: Instant) -> io::Result<Outcome> {
    let outcome = loop {
        if let Some(result) = child.try_wait_detailed().map_err(|_| unavailable())? {
            break match result {
                WaitResult::Exited(code) => Outcome::Exited(code),
                WaitResult::TimedOut => Outcome::TimedOut,
            };
        }
        if cancel.is_cancelled() || Instant::now() >= end {
            child.kill().map_err(|_| unavailable())?;
            child.wait().map_err(|_| unavailable())?;
            break if cancel.is_cancelled() {
                Outcome::Cancelled
            } else {
                Outcome::TimedOut
            };
        }
        thread::sleep(POLL);
    };
    if !child.warnings().is_empty() {
        return Err(unavailable());
    }
    Ok(outcome)
}

fn start(spec: ContainerRequest, keep_stdin: bool, stdout_only: bool) -> io::Result<Process> {
    if !supported(Some(&spec)) {
        return Err(unavailable());
    }
    let end =
        Instant::now() + Duration::from_millis(spec.timeout_ms.ok_or_else(unavailable)?.into());
    let mut child = v1::spawn(spec, Default::default()).map_err(|_| unavailable())?;
    let input = child.take_stdin().ok_or_else(unavailable)?;
    let stdout = child.take_stdout().ok_or_else(unavailable)?;
    let stderr = child.take_stderr().ok_or_else(unavailable)?;
    Process::from_pipes(
        keep_stdin.then_some(input),
        vec![stdout, stderr],
        MAX_OUTPUT,
        stdout_only,
        move |cancel| supervise(child, cancel, end),
    )
}

// Enumerate streams in a fresh, read-only container. The fixed script sees a
// manifest of validated names as data only. It does not load project profiles,
// run a command from the project or share a shell with the previous process.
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
    let mut spec = request(&control, Workspace::ReadOnly, script, &[], budget)?;
    spec.environment
        .as_mut()
        .ok_or_else(unavailable)?
        .push(("IEVOLVE_RESULTS".into(), text(&stage.work)?));
    spec.filesystem
        .as_mut()
        .ok_or_else(unavailable)?
        .readonly_paths
        .push(text(&stage.work)?);
    check(cancelled)?;
    let process = start(spec, false, false)?;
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

// Desktop projects need not be the process working directory. Reject
// overlapping tool grants: a more specific MXC allow would override a deny.
fn protect_project(spec: &mut ContainerRequest, project: Option<&Path>) -> io::Result<()> {
    let Some(project) = project else {
        return Ok(());
    };
    let files = spec.filesystem.as_mut().ok_or_else(unavailable)?;
    let root = disjoint_project(
        project,
        files.readwrite_paths.iter().chain(&files.readonly_paths),
    )?;
    let lower = root.to_lowercase();
    if !files.denied_paths.iter().any(|s| s.to_lowercase() == lower) {
        files.denied_paths.push(root);
    }
    Ok(())
}

pub(super) fn spawn(
    files: Files,
    command: &str,
    background: bool,
    tools: &[String],
    cancelled: &impl Fn() -> bool,
    project: Option<&Path>,
) -> io::Result<super::Job> {
    self_check()?;
    check(cancelled)?;
    let stage = Stage::new(&files, cancelled)?;
    let mut spec = request(
        &stage,
        Workspace::ReadOnly,
        command,
        tools,
        Duration::from_secs(60),
    )?;
    check(cancelled)?;
    protect_project(&mut spec, project)?;
    let process = start(spec, background, false)?;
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
    self_check()?;
    check(&cancelled)?;
    let stage = Stage::new(&files, &cancelled)?;
    let remaining = timeout.saturating_sub(start_time.elapsed());
    if remaining.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let mut spec = request(&stage, mode, command, tools, remaining)?;
    protect_project(&mut spec, project)?;
    check(&cancelled)?;
    let process = start(spec, false, false)?;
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
