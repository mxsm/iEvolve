use ievolve_runtime::CloudAccess;
mod agent;
mod egress;
mod evidence;
mod interactive;
mod mcp;
mod memory;
mod question;
#[cfg(feature = "learning")]
mod queue;
mod toolchains;
use std::{env, error::Error, path::Path, process::ExitCode};

const USAGE: &str = "Usage: ievolve
       ievolve --project <ancestor> run|resume|tui ...
       ievolve tui [--session <session-id>] [--mode read-only|ask|auto] [--max-usd <amount>] [--model <name>] [--effort <level>]
                   [--lang en|zh-CN|zh] [--theme terminal|dark|mono] [--motion full|off]
       ievolve --version
       ievolve auth openai --from-file <path>
       ievolve evidence status|on|off|export|search <query>
       ievolve remember <entry>
       ievolve memory [list|status|export|on|off|show|source|used|pin|unpin|local|candidate|confirm|keep|correct|delete] ...
       ievolve memory set ID kind|except|until|when|check <value>|none
       ievolve memory check|done ID
       ievolve mcp status|tools SERVER|approve SERVER [ENV ...]|revoke SERVER
       ievolve mcp rule SERVER TOOL read|write|send|unknown SECONDS
       ievolve agent dsh <linux-program-folder> [--task-mcp] [--dsh-home PATH --max-requests N] [--max-seconds N] [--check requirement=command] <goal>
       ievolve agent codex <linux-program-folder> [--task-mcp] --max-requests N [--max-seconds N] [--check requirement=command] <goal>
       ievolve agent pi <linux-program-folder> [--max-seconds N] [--check requirement=command] <goal>
       ievolve agent continue|restart <run-id>
       ievolve agent delete <run-id>
       ievolve egress allow openai
       ievolve egress revoke openai
       ievolve egress local|unrestricted|status|log
       ievolve egress selected <openai|search|domain> ...
       ievolve sandbox check
       ievolve sandbox tools status|clear
       ievolve sandbox tools set <linux-folder> ...
       ievolve run --json [options] [--plan] <goal>
       ievolve run --json [model and limit options] \"/review [branch <name> <base> | commit <id>]\"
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
        [cmd, tools, rest @ ..] if cmd == "sandbox" && tools == "tools" => toolchains::run(rest)?,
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
        [cmd, ..] if cmd == "remember" || cmd == "memory" => memory::run(args)?,
        [cmd, rest @ ..] if cmd == "evidence" => evidence::run(rest)?,
        [cmd, rest @ ..] if cmd == "egress" => egress::run(rest)?,
        [cmd, rest @ ..] if cmd == "mcp" => mcp::run(rest).await?,
        [cmd, rest @ ..] if cmd == "agent" => agent::run(rest.to_vec()).await?,
        #[cfg(feature = "learning")]
        [cmd, rest @ ..] if cmd == "queue" => queue::run(rest).await?,
        #[cfg(feature = "learning")]
        [cmd, check, folder] if cmd == "pack" && check == "check" => {
            let pack = ievolve_runtime::pack::check_pack(Path::new(folder))?;
            println!(
                "{} v{} passed static checks (cases={}, unapproved commands={}). Nothing ran.",
                pack.id(),
                pack.version(),
                pack.cases().len(),
                pack.check_count()
            );
        }
        #[cfg(feature = "learning")]
        [cmd, ..] if cmd == "pack" => return Err("Usage: ievolve pack check <folder>".into()),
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
