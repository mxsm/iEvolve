use ievolve_core::{Check, CheckResult, Verdict};
use ievolve_runtime::{
    CloudAccess,
    agents::{
        Controller,
        dsh::{DSH_VERSION, LOCAL_LIMITS, Login, Proposal, Recovery, Task},
    },
};
use serde_json::Value;
use std::{env, error::Error, ffi::OsString, path::Path, time::Duration};
type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

struct Options<'a> {
    task: Task<'a>,
    record: Option<&'a Path>,
    task_mcp: bool,
    account: Option<Login<'a>>,
    codex: Option<u32>,
}
fn parse<'a>(args: &[&'a str]) -> Result<Options<'a>> {
    parse_for(args, false)
}
fn parse_pi<'a>(args: &[&'a str]) -> Result<Options<'a>> {
    let parsed = parse(args)?;
    if parsed.account.is_some() || parsed.task_mcp || parsed.task.goal.starts_with("--") {
        return Err(super::USAGE.into());
    }
    Ok(parsed)
}
fn parse_codex<'a>(args: &[&'a str]) -> Result<Options<'a>> {
    parse_for(args, true)
}
fn parse_for<'a>(args: &[&'a str], codex: bool) -> Result<Options<'a>> {
    let [installation, options @ .., goal] = args else {
        return Err(super::USAGE.into());
    };
    let mut home = None;
    let mut requests = None;
    let mut seconds = None;
    let mut checks = Vec::new();
    let mut record = None;
    let mut task_mcp = false;
    let mut flags = options.iter().copied();
    while let Some(flag) = flags.next() {
        if flag == "--task-mcp" && !task_mcp {
            task_mcp = true;
            continue;
        }
        let value = flags.next().ok_or(super::USAGE)?;
        match flag {
            "--dsh-home" if home.is_none() && !value.is_empty() => home = Some(Path::new(value)),
            "--max-requests" if requests.is_none() => {
                requests = Some(
                    value
                        .parse::<u32>()
                        .ok()
                        .filter(|n| (1..=8).contains(n))
                        .ok_or(super::USAGE)?,
                );
            }
            "--check" if checks.len() < 64 => {
                let (label, command) = value.split_once('=').ok_or(super::USAGE)?;
                checks.push(Check {
                    requirement: label.to_owned(),
                    command: command.to_owned(),
                });
            }
            "--max-seconds" if seconds.is_none() => {
                seconds = Some(
                    value
                        .parse::<u64>()
                        .ok()
                        .filter(|n| (1..=3600).contains(n))
                        .ok_or(super::USAGE)?,
                );
            }
            "--record" if cfg!(feature = "live") && record.is_none() => {
                record = Some(Path::new(value))
            }
            _ => return Err(super::USAGE.into()),
        }
    }
    Ok(Options {
        task_mcp,
        codex: if codex {
            Some(requests.ok_or(super::USAGE)?)
        } else {
            None
        },
        account: match (home, requests) {
            (None, Some(_)) if codex => None,
            (Some(_), _) if codex => return Err(super::USAGE.into()),
            (None, None) => None,
            (Some(home), Some(requests)) => Some(Login { home, requests }),
            _ => return Err(super::USAGE.into()),
        },
        task: Task {
            installation,
            goal,
            checks,
            limit: Duration::from_secs(seconds.unwrap_or(300)),
        },
        record,
    })
}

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
        let event = update["sessionUpdate"].as_str().unwrap_or("update");
        let detail = match event {
            "agent_message_chunk" => &update["content"]["text"],
            "tool_call" => &update["title"],
            "tool_call_update" => &update["status"],
            "usage_update" => &update["used"],
            "agent_thought_chunk" => return,
            "hook" => {
                eprintln!("{}", update["title"].as_str().unwrap_or_default());
                return;
            }
            "pack" => &update["title"],
            _ => &Value::Null,
        };
        if detail.is_null() {
            return;
        }
        if let Some(text) = detail.as_str() {
            eprintln!("Agent {event:?} {text:?}");
        } else {
            eprintln!("Agent {event:?} {detail}");
        }
    }
    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
    fn approve(&mut self, request: &Value) -> bool {
        let prompt = format!("Requested action\n{}", display_request(request));
        let ask = move || super::egress::confirm(&prompt, "this isolated run only").is_ok();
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

pub(super) async fn run(args: Vec<OsString>) -> Result {
    let cancelled = Arc::new(AtomicBool::new(false));
    let pi = args.first().is_some_and(|s| s == "pi");
    let mut owner = Console {
        cancelled: Arc::clone(&cancelled),
        task_mcp: false,
        pi,
    };
    let mut job =
        tokio::task::spawn_blocking(move || blocking(args, &mut owner).map_err(|e| e.to_string()));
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

fn show(results: &[CheckResult]) {
    for result in results {
        println!(
            "Check {:?}  {:?}  {}ms\n{:?}",
            result.check.requirement, result.verdict, result.duration_ms, result.output
        );
    }
}

fn blocking(args: Vec<OsString>, owner: &mut Console) -> Result {
    let args = args
        .iter()
        .map(|s| s.to_str().ok_or(super::USAGE))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let project = env::current_dir()?.canonicalize()?;
    let access = CloudAccess::system()?;
    if let ["delete", id] = args.as_slice() {
        super::egress::confirm(
            &format!(
                "Delete the receipt and any saved edits for run {id:?}? Its temporary session has already been removed."
            ),
            &format!("project {project:?}"),
        )?;
        access.delete_agent_run(&project, id)?;
        println!("Agent receipt deleted.");
        return Ok(());
    }
    if let [choice @ ("continue" | "restart"), id, option @ ..] = args.as_slice() {
        let record = match option {
            [] => None,
            ["--record", file] if cfg!(feature = "live") => {
                let path = Path::new(file);
                super::question::validate_record(path, &project)?;
                super::egress::confirm(
                    &format!(
                        "Save private model input and output to {path:?}? Use only an example repository."
                    ),
                    "this recording",
                )?;
                Some(path)
            }
            _ => return Err(super::USAGE.into()),
        };
        let mode = if *choice == "continue" {
            Recovery::Continue
        } else {
            Recovery::Restart
        };
        let run = access.recover_agent(&project, id, mode, record, owner)?;
        return review(run, &access, &project, owner);
    }
    let [kind @ ("dsh" | "codex" | "pi"), rest @ ..] = args.as_slice() else {
        return Err(super::USAGE.into());
    };
    let Options {
        task_mcp,
        task,
        record,
        account,
        codex,
    } = if *kind == "pi" {
        parse_pi(rest)?
    } else if *kind == "codex" {
        parse_codex(rest)?
    } else {
        parse(rest)?
    };
    owner.task_mcp = task_mcp;
    if let Some(output) = record {
        super::question::validate_record(output, &project)?;
        super::egress::confirm(
            &format!(
                "Write a private agent trace with project text to {output:?}? Use only an example repository."
            ),
            "recording this run",
        )?;
    }
    let version = if *kind == "pi" {
        ievolve_runtime::agents::pi::VERSION
    } else if codex.is_some() {
        ievolve_runtime::agents::codex::VERSION
    } else {
        DSH_VERSION
    };
    eprintln!("Project {project:?}\n{kind} {version}. Use a program folder without credentials.");
    let run = if let Some(requests) = codex {
        eprintln!(
            "OpenAI API key. Time {}s and {requests} model requests enforced. Turns and tokens observed. Cost unknown. Up to 96 KiB input and 2048 output tokens per request.",
            task.limit.as_secs()
        );
        access.codex(&project, task, owner, requests)?
    } else if let Some(login) = account {
        eprintln!(
            "DeepSeek account. Time {}s and {} model requests enforced. Turns and tokens observed. Cost unknown. Up to 64 KiB input per request and 2048 output tokens per request.",
            task.limit.as_secs(),
            login.requests
        );
        access.signed_dsh(&project, task, owner, login)?
    } else {
        eprintln!(
            "Local Ollama. Time {}s {:?}, turns {:?}, tokens {:?}, zero cloud cost {:?}.",
            task.limit.as_secs(),
            LOCAL_LIMITS.time,
            LOCAL_LIMITS.turns,
            LOCAL_LIMITS.tokens,
            LOCAL_LIMITS.cost
        );
        if *kind == "pi" {
            eprintln!(
                "Pi requires a Linux x64 sandbox and uses {}. Approve each read and edit separately.",
                ievolve_runtime::LOCAL_MODEL
            );
            access.local_pi(&project, task, owner)?
        } else {
            access.local_dsh(&project, task, owner)?
        }
    };
    if let Some(path) = record {
        serde_json::to_writer_pretty(std::fs::File::create_new(path)?, &run.attempt().trace)?;
    }
    if owner.cancelled() && run.verdict() == Verdict::Passed {
        return Err("Cancelled before publication.".into());
    }
    review(run, &access, &project, owner)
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
        println!("\nWith the original tests");
        show(&run.results);
        println!("\nWith the tests changed by the agent");
        show(changed);
    } else {
        show(&run.results);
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
    if run.verdict() != Verdict::Passed {
        println!(
            "Saved for recovery. Use ievolve agent continue {0}, ievolve agent restart {0} or ievolve agent delete {0}.",
            run.id
        );
    }
    if run.depends_on_changed_tests() {
        super::egress::confirm(
            "The checks fail with the original tests. They pass only with the tests changed by the agent. Apply the changes shown above, including those tests?",
            &format!("project {project:?}"),
        )?;
        if owner.cancelled() {
            return Err("Cancelled before publication.".into());
        }
        run.accept_with_changed_tests(access)?;
        println!("Accepted with changed tests.");
        return Ok(());
    }
    if run.verdict() != Verdict::Passed {
        return Err("The project is unchanged. The proposal did not pass verification.".into());
    }
    if !outcome.changes.is_empty() {
        super::egress::confirm(
            "Apply exactly the changes shown above?",
            &format!("project {project:?}"),
        )?;
        if owner.cancelled() {
            return Err("Cancelled before publication.".into());
        }
        run.accept(access)?;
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
    #[test]
    fn pi_only_accepts_local_sandbox_options() -> Result {
        let options = parse_pi(&[
            "/opt/pi",
            "--max-seconds",
            "180",
            "--check",
            "unit=test x = x",
            "--check",
            "lint=true",
            "fix the example",
        ])?;
        assert_eq!(options.task.installation, "/opt/pi");
        assert_eq!(options.task.limit, Duration::from_secs(180));
        assert_eq!(options.task.goal, "fix the example");
        assert_eq!(options.task.checks.len(), 2);
        assert_eq!(options.task.checks[0].command, "test x = x");
        assert_eq!(options.task.checks[1].requirement, "lint");
        assert!(!options.task_mcp && options.account.is_none() && options.codex.is_none());
        assert_eq!(
            parse_pi(&["/opt/pi", "task"])?.task.limit,
            Duration::from_secs(300)
        );
        for flags in [
            vec!["--task-mcp"],
            vec!["--dsh-home", "profile", "--max-requests", "2"],
            vec!["--max-requests", "2"],
            vec!["--no-sandbox"],
            vec!["--mode", "auto"],
            vec!["--model", "other"],
            vec!["--max-seconds", "0"],
            vec!["--max-seconds", "3601"],
            vec!["--max-seconds", "60", "--max-seconds", "30"],
            vec!["--check", "unpaired"],
        ] {
            let mut args = vec!["/opt/pi"];
            args.extend(flags);
            args.push("task");
            assert!(parse_pi(&args).is_err(), "{args:?}");
        }
        assert!(parse_pi(&["/opt/pi", "--no-sandbox"]).is_err());
        let trace = parse_pi(&["/opt/pi", "--record", "sample.json", "task"]);
        if cfg!(feature = "live") {
            assert_eq!(trace?.record, Some(Path::new("sample.json")));
        } else {
            assert!(trace.is_err());
        }
        Ok(())
    }

    #[test]
    fn cloud_requires_an_explicit_profile_and_request_cap() -> Result {
        for flags in [
            vec!["--dsh-home", "dedicated"],
            vec!["--max-requests", "3"],
            vec!["--dsh-home", "dedicated", "--max-requests", "0"],
            vec!["--dsh-home", "dedicated", "--max-requests", "9"],
        ] {
            let mut args = vec!["program"];
            args.extend(flags);
            args.push("task");
            assert!(parse(&args).is_err());
        }
        let args = [
            "program",
            "--max-requests",
            "3",
            "--dsh-home",
            "dedicated",
            "task",
        ];
        let parsed = parse(&args)?;
        let account = parsed.account.ok_or("missing account")?;
        assert_eq!(account.home, Path::new("dedicated"));
        assert_eq!(account.requests, 3);
        Ok(())
    }
    #[test]
    fn codex_requires_its_own_explicit_limit() -> Result {
        let options = parse_codex(&["program", "--max-requests", "3", "goal"])?;
        assert_eq!(options.codex, Some(3));
        assert!(options.account.is_none());
        for invalid in [
            vec!["program", "task"],
            vec![
                "program",
                "--dsh-home",
                "profile",
                "--max-requests",
                "3",
                "task",
            ],
            vec!["program", "--max-requests", "9", "task"],
        ] {
            assert!(parse_codex(&invalid).is_err());
        }
        Ok(())
    }
    #[test]
    fn mcp_requires_a_single_opt_in_flag() -> Result {
        assert!(!parse(&["program", "task"])?.task_mcp);
        assert!(parse(&["program", "--task-mcp", "task"])?.task_mcp);
        assert!(parse_codex(&["program", "--task-mcp", "--max-requests", "2", "task"])?.task_mcp);
        assert!(parse(&["program", "--task-mcp", "--task-mcp", "task"]).is_err());
        Ok(())
    }
    #[test]
    fn only_explicit_local_runs_and_bounded_limits() -> Result {
        assert!(parse(&["dir", "--max-seconds", "0", "test"]).is_err());
        assert!(parse(&["dir", "--max-seconds", "3601", "test"]).is_err());
        assert!(parse(&["dir", "--model", "other", "test"]).is_err());
        assert!(parse(&["dir", "--check", "unpaired", "test"]).is_err());
        let Options { task, .. } = parse(&["dir", "--check", "result=a=b", "goal"])?;
        assert_eq!(task.checks[0].command, "a=b");
        assert_eq!(task.goal, "goal");
        Ok(())
    }
}
