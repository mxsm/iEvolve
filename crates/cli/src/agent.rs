use crate::args::{Agent, Codex, Delegate, Dsh, Recover};
use ievolve_core::{CheckResult, Verdict};
use ievolve_runtime::{
    CloudAccess,
    agents::{
        Controller,
        dsh::{DSH_VERSION, LOCAL_LIMITS, Login, Proposal, Recovery, Task},
        progress::{ProgressLine, ProgressStream},
    },
};
use serde_json::Value;
use std::{
    error::Error,
    path::{Path, PathBuf},
    time::Duration,
};
type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

fn display_request(request: &Value) -> String {
    let mut display = String::new();
    for c in format!("{request:#}").chars() {
        if matches!(c, '\n' | '"' | '\'' | '\\') {
            display.push(c)
        } else {
            display.extend(c.escape_debug())
        }
    }
    display
}
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
struct Console {
    progress: ProgressStream,
    cancelled: Arc<AtomicBool>,
    task_mcp: bool,
    pi: bool,
}

fn wait_for_pi_approval(reply: std::sync::mpsc::Receiver<bool>, cancelled: &AtomicBool) -> bool {
    while !cancelled.load(Ordering::Acquire) {
        match reply.recv_timeout(Duration::from_millis(40)) {
            Ok(yes) => return yes && !cancelled.load(Ordering::Acquire),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => break,
        }
    }
    false
}
impl Controller for Console {
    fn task_mcp(&self) -> bool {
        self.task_mcp
    }
    fn progress(&mut self, update: &Value) {
        if self.cancelled() {
            return;
        }
        match self.progress.observe(update) {
            Some(ievolve_core::AgentEvent::Text(text)) => eprintln!("Agent {text:?}"),
            Some(ievolve_core::AgentEvent::Worker(step)) => {
                eprintln!("{}", ProgressLine::from(step))
            }
            _ => {}
        }
    }
    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
    fn approve(&mut self, request: &Value) -> bool {
        let prompt = format!("Requested action\n{}", display_request(request));
        let ask = move || super::confirm::confirm(&prompt, "this isolated run only").is_ok();
        if !self.pi {
            return ask();
        }
        // A terminal read can remain blocked after Ctrl-C. Only this one-shot
        // CLI reader may outlive the attempt, never the sandbox or a grant.
        let (answer, reply) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = answer.send(ask());
        });
        wait_for_pi_approval(reply, &self.cancelled)
    }
}

pub(super) async fn run(project: PathBuf, command: Agent) -> Result {
    let cancelled = Arc::new(AtomicBool::new(false));
    let pi = matches!(command, Agent::Pi(_));
    let mut owner = Console {
        progress: Default::default(),
        cancelled: Arc::clone(&cancelled),
        task_mcp: false,
        pi,
    };
    let mut job = tokio::task::spawn_blocking(move || {
        blocking(&project, &command, &mut owner).map_err(|e| e.to_string())
    });
    tokio::select! {
        result=&mut job=>result??,
        _=tokio::signal::ctrl_c()=>{
            cancelled.store(true,Ordering::Release);
            if pi { eprintln!("Cancelling the isolated Pi task."); }
            else { eprintln!("Cancelling the isolated task. Decline any pending approval."); }
            job.await??;
        }
    }
    Ok(())
}

fn show(results: &[CheckResult], observation: bool) {
    for result in results {
        let label = if observation {
            format!("Observation {:?}", result.verdict)
        } else {
            ProgressLine::checked(result.verdict).to_string()
        };
        println!(
            "{label}  {:?}  {}ms\n{:?}",
            result.check.requirement, result.duration_ms, result.output
        );
    }
}

fn recover(
    project: &Path,
    saved: &Recover,
    mode: Recovery,
    access: &CloudAccess,
    owner: &mut Console,
) -> Result {
    let record = saved.record.path();
    if let Some(path) = record {
        super::question::validate_record(path, project)?;
        super::confirm::confirm(
            &format!(
                "Save private model input and output to {path:?}? Use only an example repository."
            ),
            "this recording",
        )?;
    }
    let run = access.recover_agent(project, &saved.run, mode, record, owner)?;
    review(run, access, project, owner)
}

fn blocking(project: &Path, command: &Agent, owner: &mut Console) -> Result {
    let access = CloudAccess::system()?;
    let (kind, given, task_mcp) = match command {
        Agent::Status { run } => {
            if let Some(status) = access.agent_publication(project, run)? {
                println!(
                    "Applied {:?}\nPending {:?}\nConflicts {:?}",
                    status.applied, status.pending, status.conflicts
                );
                if !status.conflicts.is_empty() || !status.pending.is_empty() {
                    println!("Publication incomplete. Verification of the project is pending.");
                } else if status.revised {
                    println!(
                        "Published under a revised specification. The original requirement failed."
                    );
                }
            } else {
                println!("This run has no per-file publication record.");
            }
            return Ok(());
        }
        Agent::Delete { run } => {
            super::confirm::confirm(
                &format!(
                    "Delete the receipt and any saved edits for run {run:?}? Its temporary session has already been removed."
                ),
                &format!("project {project:?}"),
            )?;
            access.delete_agent_run(project, run)?;
            println!("Agent receipt deleted.");
            return Ok(());
        }
        Agent::Continue(saved) => {
            return recover(project, saved, Recovery::Continue, &access, owner);
        }
        Agent::Restart(saved) => {
            return recover(project, saved, Recovery::Restart, &access, owner);
        }
        Agent::Dsh(Dsh { task, task_mcp, .. }) => ("dsh", task, *task_mcp),
        Agent::Codex(Codex { task, task_mcp, .. }) => ("codex", task, *task_mcp),
        Agent::Pi(task) => ("pi", task, false),
    };
    let task = task(given);
    let record = given.record.path();
    owner.task_mcp = task_mcp;
    if let Some(output) = record {
        super::question::validate_record(output, project)?;
        super::confirm::confirm(
            &format!(
                "Write a private agent trace with project text to {output:?}? Use only an example repository."
            ),
            "recording this run",
        )?;
    }
    let version = match command {
        Agent::Pi(_) => ievolve_runtime::agents::pi::VERSION,
        Agent::Codex(_) => ievolve_runtime::agents::codex::VERSION,
        _ => DSH_VERSION,
    };
    eprintln!("Project {project:?}\n{kind} {version}. Use a program folder without credentials.");
    let run = if let Agent::Codex(Codex { max_requests, .. }) = command {
        eprintln!(
            "OpenAI API key. Time {}s and {max_requests} model requests enforced. Turns and tokens observed. Cost unknown. Up to 96 KiB input and 2048 output tokens per request.",
            task.limit.as_secs()
        );
        access.codex(project, task, owner, *max_requests)?
    } else if let Some(login) = account(command) {
        eprintln!(
            "DeepSeek account. Time {}s and {} model requests enforced. Turns and tokens observed. Cost unknown. Up to 64 KiB input per request and 2048 output tokens per request.",
            task.limit.as_secs(),
            login.requests
        );
        access.signed_dsh(project, task, owner, login)?
    } else {
        eprintln!(
            "Local Ollama. Time {}s {:?}, turns {:?}, tokens {:?}, zero cloud cost {:?}.",
            task.limit.as_secs(),
            LOCAL_LIMITS.time,
            LOCAL_LIMITS.turns,
            LOCAL_LIMITS.tokens,
            LOCAL_LIMITS.cost
        );
        if kind == "pi" {
            eprintln!(
                "Pi requires a Linux x64 sandbox and uses {}. Approve each read and edit separately.",
                ievolve_runtime::LOCAL_MODEL
            );
            access.local_pi(project, task, owner)?
        } else {
            access.local_dsh(project, task, owner)?
        }
    };
    if let Some(path) = record {
        serde_json::to_writer_pretty(std::fs::File::create_new(path)?, &run.attempt().trace)?;
    }
    review(run, &access, project, owner)
}

fn task(given: &Delegate) -> Task<'_> {
    Task {
        installation: &given.folder,
        goal: &given.goal,
        checks: given.check.clone(),
        limit: Duration::from_secs(given.max_seconds.unwrap_or(300)),
    }
}

/// A paid DSH run needs both the private profile and a request limit.
fn account(command: &Agent) -> Option<Login<'_>> {
    let Agent::Dsh(dsh) = command else {
        return None;
    };
    Some(Login {
        home: dsh.dsh_home.as_deref()?,
        requests: dsh.max_requests?,
    })
}

fn review(run: Proposal, access: &CloudAccess, project: &Path, owner: &Console) -> Result {
    let outcome = run.attempt();
    let tokens = run
        .usage
        .total_tokens
        .map(|n| n.to_string())
        .unwrap_or_else(|| "unknown".into());
    println!(
        "Run {}  stop {:?}  exit {:?}  model requests {}  tokens {tokens}",
        run.id, outcome.stop, outcome.status.status, run.usage.requests
    );
    if let Some(changed) = &run.changed_results {
        for receipt in run.verification_results() {
            println!(
                "{}  {:?}",
                ProgressLine::checked(receipt.verdict),
                receipt.check.requirement
            );
        }
        println!("\nWith the original tests");
        show(&run.results, true);
        println!("\nWith the tests changed by the agent");
        show(changed, true);
    } else {
        show(&run.results, false);
    }
    println!("Verification {:?}", run.verdict());
    for (name, before, after) in run.preview() {
        println!("File {name:?}\nBefore {before:?}\nAfter {after:?}");
    }
    for (label, files) in [
        ("Changed existing tests", &run.tests.changed),
        ("Added test settings", &run.tests.added_helpers),
        ("Added tests", &run.tests.added),
        ("Can also change what the checks run", &run.tests.review),
    ] {
        if !files.is_empty() {
            println!("{label}: {files:?}");
        }
    }
    if !run.tests.review.is_empty() {
        println!(
            "Review the changed check entry points or embedded tests. The proposal has not been applied."
        );
    }
    if run.verdict() != Verdict::Passed {
        println!(
            "Saved for recovery. Use ievolve agent continue {0}, ievolve agent restart {0} or ievolve agent delete {0}.",
            run.id
        );
    }
    if owner.cancelled() || run.expired() {
        return Err(
            "The task was cancelled or timed out. No further checks or publication.".into(),
        );
    }
    if run.depends_on_changed_tests() {
        super::confirm::confirm(
            "The original requirement failed. Adopt this revised specification and rerun all checks before applying these exact changes? The original result stays failed.",
            &format!("project {project:?}"),
        )?;
        if owner.cancelled() {
            return Err("Cancelled before publication.".into());
        }
        run.accept_changed_cancellable(access, || owner.cancelled())?;
        println!(
            "Applied after a fresh check of the revised specification. The original requirement failed."
        );
        return Ok(());
    }
    if run.verdict() != Verdict::Passed {
        return Err("The project is unchanged. The proposal did not pass verification.".into());
    }
    if !outcome.changes.is_empty() {
        super::confirm::confirm(
            "Apply exactly the changes shown above?",
            &format!("project {project:?}"),
        )?;
        if owner.cancelled() {
            return Err("Cancelled before publication.".into());
        }
        run.accept_cancellable(access, || owner.cancelled())?;
        println!("Accepted.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pi_cancellation_does_not_wait_for_a_pending_approval() {
        use std::{sync::mpsc, thread};
        let (prompt, reply) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let signal = cancelled.clone();
        let delayed = thread::spawn(move || {
            signal.store(true, Ordering::Release);
            thread::sleep(Duration::from_millis(250));
            let _ = prompt.send(true);
        });
        let approved = wait_for_pi_approval(reply, &cancelled);
        assert!(delayed.join().is_ok());
        assert!(!approved);
    }
    fn parsed(args: &[&str]) -> Result<Agent> {
        let args = ["agent"].iter().chain(args).map(Into::into);
        match crate::args::parse(args)?.command {
            Some(crate::args::Command::Agent(agent)) => Ok(agent),
            _ => Err("expected an agent command".into()),
        }
    }

    #[test]
    fn pi_only_accepts_local_sandbox_options() -> Result {
        let Agent::Pi(pi) = parsed(&[
            "pi",
            "/opt/pi",
            "--max-seconds",
            "180",
            "--check",
            "unit=test x = x",
            "--check",
            "lint=true",
            "fix the example",
        ])?
        else {
            return Err("expected Pi".into());
        };
        let options = task(&pi);
        assert_eq!(options.installation, "/opt/pi");
        assert_eq!(options.limit, Duration::from_secs(180));
        assert_eq!(options.goal, "fix the example");
        assert_eq!(options.checks.len(), 2);
        assert_eq!(options.checks[0].command, "test x = x");
        assert_eq!(options.checks[1].requirement, "lint");
        let Agent::Pi(pi) = parsed(&["pi", "/opt/pi", "task"])? else {
            return Err("expected Pi".into());
        };
        assert_eq!(task(&pi).limit, Duration::from_secs(300));
        for flags in [
            &["--task-mcp"][..],
            &["--dsh-home", "profile", "--max-requests", "2"],
            &["--max-requests", "2"],
            &["--no-sandbox"],
            &["--mode", "auto"],
            &["--model", "other"],
            &["--max-seconds", "0"],
            &["--max-seconds", "3601"],
            &["--max-seconds", "60", "--max-seconds", "30"],
            &["--check", "unpaired"],
        ] {
            let args = [&["pi", "/opt/pi"], flags, &["task"]].concat();
            assert!(parsed(&args).is_err(), "{args:?}");
        }
        assert!(parsed(&["pi", "/opt/pi", "--no-sandbox"]).is_err());
        let trace = parsed(&["pi", "/opt/pi", "--record", "sample.json", "task"]);
        if cfg!(feature = "live") {
            assert!(matches!(
                trace?,
                Agent::Pi(pi) if pi.record.path() == Some(Path::new("sample.json"))
            ));
        } else {
            assert!(trace.is_err());
        }
        Ok(())
    }

    #[test]
    fn cloud_requires_an_explicit_profile_and_request_cap() -> Result {
        for flags in [
            &["--dsh-home", "dedicated"][..],
            &["--max-requests", "3"],
            &["--dsh-home", "dedicated", "--max-requests", "0"],
            &["--dsh-home", "dedicated", "--max-requests", "9"],
        ] {
            assert!(parsed(&[&["dsh", "program"], flags, &["task"]].concat()).is_err());
        }
        let command = parsed(&[
            "dsh",
            "program",
            "--max-requests",
            "3",
            "--dsh-home",
            "dedicated",
            "task",
        ])?;
        let account = account(&command).ok_or("missing account")?;
        assert_eq!(account.home, Path::new("dedicated"));
        assert_eq!(account.requests, 3);
        assert!(super::account(&parsed(&["dsh", "program", "task"])?).is_none());
        Ok(())
    }

    #[test]
    fn codex_requires_its_own_explicit_limit() -> Result {
        let command = parsed(&["codex", "program", "--max-requests", "3", "goal"])?;
        assert!(account(&command).is_none());
        assert!(matches!(command, Agent::Codex(codex) if codex.max_requests == 3));
        for invalid in [
            &["codex", "program", "task"][..],
            &[
                "codex",
                "program",
                "--dsh-home",
                "profile",
                "--max-requests",
                "3",
                "task",
            ],
            &["codex", "program", "--max-requests", "9", "task"],
        ] {
            assert!(parsed(invalid).is_err());
        }
        Ok(())
    }

    #[test]
    fn mcp_requires_a_single_opt_in_flag() -> Result {
        let offered = |args: &[&str]| -> Result<bool> {
            match parsed(args)? {
                Agent::Dsh(dsh) => Ok(dsh.task_mcp),
                Agent::Codex(codex) => Ok(codex.task_mcp),
                _ => Err("expected DSH or Codex".into()),
            }
        };
        assert!(!offered(&["dsh", "program", "task"])?);
        assert!(offered(&["dsh", "program", "--task-mcp", "task"])?);
        assert!(offered(&[
            "codex",
            "program",
            "--task-mcp",
            "--max-requests",
            "2",
            "task"
        ])?);
        assert!(offered(&["dsh", "program", "--task-mcp", "--task-mcp", "task"]).is_err());
        Ok(())
    }

    #[test]
    fn only_explicit_local_runs_and_bounded_limits() -> Result {
        for flags in [
            ["--max-seconds", "0"],
            ["--max-seconds", "3601"],
            ["--model", "other"],
            ["--check", "unpaired"],
        ] {
            assert!(parsed(&[&["dsh", "dir"], &flags[..], &["test"]].concat()).is_err());
        }
        let Agent::Dsh(dsh) = parsed(&["dsh", "dir", "--check", "result=a=b", "goal"])? else {
            return Err("expected DSH".into());
        };
        assert_eq!(task(&dsh.task).checks[0].command, "a=b");
        assert_eq!(task(&dsh.task).goal, "goal");
        Ok(())
    }
}
