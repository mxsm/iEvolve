use ievolve_runtime::CloudAccess;
mod interactive;
mod question;
use std::{
    env,
    error::Error,
    io::{self, IsTerminal, Write},
    path::Path,
    process::ExitCode,
};

const USAGE: &str = "Usage: ievolve
       ievolve --project <ancestor> run|resume|tui ...
       ievolve tui [--session <session-id>] [--mode read-only|ask|auto] [--max-usd <amount>] [--model <name>] [--effort <level>]
       ievolve --version
       ievolve auth openai --from-file <path>
       ievolve egress allow openai
       ievolve egress revoke openai
       ievolve sandbox check
       ievolve run --json [options] [--plan] <goal>
       ievolve resume --json <session-id> [options] [--plan | --approve-plan] <follow-up>
       ievolve watch --json <session-id>
       ievolve events --json <session-id> --after <sequence>
       ievolve undo <session-id> <message-number>
Options for run and resume
       [--model <name>] [--effort <level>]
       [--mode read-only|ask|auto | --sandbox] [--deny-write <relative-path>]
       [--check <requirement=command>] [--remove-check <requirement>]
       [--max-seconds <count>] [--max-turns <count>] [--max-tokens <count>] [--max-usd <amount>]
       Use --deny-write <relative-path> with --mode ask or auto to keep a path read-only.";

fn confirm(project: &str) -> Result<(), Box<dyn Error>> {
    eprintln!(
        "Project {project}
OpenAI (api.openai.com) will receive the conversation, files the model reads,
command output and instructions from AGENTS.md or CLAUDE.md.
Unread files and recognized keys are excluded. Files ignored by .gitignore
require separate permission. Key detection cannot recognize every secret.
By default, OpenAI does not use API data for training. Abuse monitoring logs
may be kept for up to 30 days, with exceptions for legal and safety needs.
Withdraw permission with 'ievolve egress revoke openai'."
    );
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err("An interactive terminal is required to grant permission.".into());
    }
    eprint!("Allow OpenAI for this project? Type yes to confirm [no] ");
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    if answer.trim() != "yes" {
        return Err("Permission unchanged.".into());
    }
    Ok(())
}

async fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let (root, args) = match args.as_slice() {
        [flag, path, rest @ ..] if flag == "--project" => {
            if !rest
                .first()
                .is_some_and(|s| s == "run" || s == "resume" || s == "tui")
            {
                return Err(USAGE.into());
            }
            (Some(Path::new(path)), rest)
        }
        args => (None, args),
    };
    match args {
        [] => question::tui(root, &[])?,
        [cmd, rest @ ..] if cmd == "tui" => question::tui(root, rest)?,
        [cmd, check] if cmd == "sandbox" && check == "check" => {
            ievolve_runtime::self_check()?;
            println!(
                "Sandbox checks passed. Desktop writes, private reads and network access were blocked. A temporary project edit succeeded."
            );
        }
        [cmd, json, rest @ ..] if cmd == "run" && json == "--json" => {
            question::run(root, None, rest).await?
        }
        [cmd, json, id, rest @ ..] if cmd == "resume" && json == "--json" => {
            question::run(root, Some(question::SessionId::parse(id)?), rest).await?
        }
        [cmd, json, id] if cmd == "watch" && json == "--json" => {
            question::watch(question::SessionId::parse(id)?)?
        }
        [cmd, rest @ ..] if cmd == "events" => question::events(rest)?,
        [cmd, id, message] if cmd == "undo" => {
            question::undo(question::SessionId::parse(id)?, message).await?
        }
        [version] if version == "--version" => println!("ievolve {}", env!("CARGO_PKG_VERSION")),
        [auth, name, flag, path] if auth == "auth" && name == "openai" && flag == "--from-file" => {
            CloudAccess::system()?.import(Path::new(path)).await?;
            println!(
                "OpenAI key saved in the system credential store. Delete the original file when ready."
            );
        }
        [egress, action, name]
            if egress == "egress"
                && name == "openai"
                && (action == "allow" || action == "revoke") =>
        {
            let project = env::current_dir()?.canonicalize()?;
            let display = project.to_string_lossy();
            let mut label = String::new();
            for c in display.strip_prefix(r"\\?\").unwrap_or(&display).chars() {
                if c.is_control() {
                    label.extend(c.escape_default());
                } else {
                    label.push(c);
                }
            }
            let allow = action == "allow";
            if allow {
                confirm(&label)?;
            }
            CloudAccess::system()?.set(&project, allow)?;
            println!(
                "OpenAI access {} for {label}.",
                if allow { "allowed" } else { "revoked" }
            );
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
