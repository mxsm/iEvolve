use ievolve_core::{Check, CheckResult, Verdict};
use ievolve_runtime::{
    CloudAccess,
    agents::{
        Controller,
        dsh::{DSH_VERSION, LOCAL_LIMITS, Task},
    },
};
use serde_json::Value;
use std::{env, error::Error, ffi::OsString, path::Path, time::Duration};
type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

fn parse<'a>(args: &[&'a str]) -> Result<(Task<'a>, Option<&'a Path>)> {
    let [installation, options @ .., goal] = args else {
        return Err(super::USAGE.into());
    };
    let mut seconds = None;
    let mut checks = Vec::new();
    let mut record = None;
    let mut flags = options.iter().copied();
    while let Some(flag) = flags.next() {
        let value = flags.next().ok_or(super::USAGE)?;
        match flag {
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
    Ok((
        Task {
            installation,
            goal,
            checks,
            limit: Duration::from_secs(seconds.unwrap_or(300)),
        },
        record,
    ))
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
struct Console;
impl Controller for Console {
    fn progress(&mut self, update: &Value) {
        let event = update["sessionUpdate"].as_str().unwrap_or("update");
        let detail = match event {
            "agent_message_chunk" => &update["content"]["text"],
            "tool_call" => &update["title"],
            "tool_call_update" => &update["status"],
            "usage_update" => &update["used"],
            "agent_thought_chunk" => return,
            _ => &Value::Null,
        };
        if let Some(text) = detail.as_str() {
            eprintln!("DSH {event:?} {text:?}");
        } else {
            eprintln!("DSH {event:?} {detail}");
        }
    }
    fn cancelled(&self) -> bool {
        false
    }
    fn approve(&mut self, request: &Value) -> bool {
        super::egress::confirm(
            &format!("Requested action\n{}", display_request(request)),
            "this isolated run only",
        )
        .is_ok()
    }
}

pub(super) async fn run(args: Vec<OsString>) -> Result {
    tokio::task::spawn_blocking(move || blocking(args).map_err(|e| e.to_string())).await??;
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

fn blocking(args: Vec<OsString>) -> Result {
    let args = args
        .iter()
        .map(|s| s.to_str().ok_or(super::USAGE))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let project = env::current_dir()?.canonicalize()?;
    let access = CloudAccess::system()?;
    if let ["delete", id] = args.as_slice() {
        super::egress::confirm(
            &format!(
                "Delete the agent receipt {id:?}? Its temporary session has already been removed."
            ),
            &format!("project {project:?}"),
        )?;
        access.delete_agent_run(&project, id)?;
        println!("Agent receipt deleted.");
        return Ok(());
    }
    let ["dsh", rest @ ..] = args.as_slice() else {
        return Err(super::USAGE.into());
    };
    let (task, record) = parse(rest)?;
    if let Some(output) = record {
        super::question::validate_record(output, &project)?;
        super::egress::confirm(
            &format!(
                "Write a private ACP trace with project text to {output:?}? Use only an example repository."
            ),
            "recording this run",
        )?;
    }
    eprintln!(
        "Project {project:?}\nDSH {DSH_VERSION} with local Ollama. Use a program folder without credentials."
    );
    eprintln!(
        "Time {}s {:?}, turns {:?}, tokens {:?}, zero cloud cost {:?}.",
        task.limit.as_secs(),
        LOCAL_LIMITS.time,
        LOCAL_LIMITS.turns,
        LOCAL_LIMITS.tokens,
        LOCAL_LIMITS.cost
    );
    let run = access.local_dsh(&project, task, &mut Console)?;
    if let Some(path) = record {
        serde_json::to_writer_pretty(std::fs::File::create_new(path)?, &run.attempt().trace)?;
    }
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
    if run.depends_on_changed_tests() {
        super::egress::confirm(
            "The checks fail with the original tests. They pass only with the tests changed by the agent. Apply the changes shown above, including those tests?",
            &format!("project {project:?}"),
        )?;
        run.accept_with_changed_tests(&access)?;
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
        run.accept(&access)?;
        println!("Accepted.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_local_runs_and_bounded_limits() -> Result {
        assert!(parse(&["dir", "--max-seconds", "0", "test"]).is_err());
        assert!(parse(&["dir", "--max-seconds", "3601", "test"]).is_err());
        assert!(parse(&["dir", "--model", "other", "test"]).is_err());
        assert!(parse(&["dir", "--check", "unpaired", "test"]).is_err());
        let (task, _) = parse(&["dir", "--check", "result=a=b", "goal"])?;
        assert_eq!(task.checks[0].command, "a=b");
        assert_eq!(task.goal, "goal");
        Ok(())
    }
}
