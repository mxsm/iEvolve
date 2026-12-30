use args::{Cli, Command, Exec, Sandbox};
use project::Project;
use std::{
    env,
    error::Error,
    io::{self, Write},
    process::ExitCode,
};

mod agent;
mod args;
mod confirm;
mod doctor;
mod egress;
#[cfg(feature = "learning")]
mod eval;
mod evidence;
mod input;
mod interactive;
mod legacy;
mod login;
mod mcp;
mod memory;
mod output;
#[cfg(feature = "learning")]
mod pack;
mod project;
mod question;
#[cfg(feature = "learning")]
mod queue;
mod sandbox;
mod sessions;
mod toolchains;

async fn run(cli: Cli) -> Result<(), Box<dyn Error>> {
    if let Some(path) = &cli.location.directory {
        env::set_current_dir(path)
            .map_err(|error| args::usage(format!("Cannot open --cd {path:?}: {error}")))?;
    }
    let project = Project::find(cli.location.project.as_deref())?;
    let root = &project.root;
    match cli.command {
        None => question::open(&project, None, &cli.open)?,
        Some(Command::Resume(resume)) => sessions::resume(&project, &resume)?,
        Some(Command::Fork(fork)) => sessions::fork(root, &fork)?,
        Some(Command::Exec(exec)) => match *exec {
            Exec::New(task) => question::run(&project, None, &task, false).await?,
            Exec::Resume(resume) => {
                question::run(
                    &project,
                    resume.target().as_ref(),
                    &resume.task,
                    resume.approve_plan,
                )
                .await?
            }
        },
        Some(Command::Review(review)) => question::review(&project, &review).await?,
        Some(Command::Undo(undo)) => question::undo(root, &undo).await?,
        Some(Command::Watch(watch)) => question::watch(root, &watch.session)?,
        Some(Command::Events(events)) => question::events(root, &events)?,
        Some(Command::Login(login)) => {
            login::login(&login).await?;
        }
        Some(Command::Logout) => login::logout()?,
        Some(Command::Doctor) => doctor::run(root)?,
        Some(Command::Completion(shell)) => args::completion(shell.name, &mut io::stdout())?,
        Some(Command::Remember(entry)) => memory::remember(root, &entry)?,
        Some(Command::Memory(memory)) => memory::run(root, memory.command.as_ref())?,
        Some(Command::Evidence(evidence)) => evidence::run(root, &evidence)?,
        Some(Command::Egress(egress)) => egress::run(root, &egress)?,
        Some(Command::Mcp(mcp)) => mcp::run(root, &mcp).await?,
        Some(Command::Sandbox(Sandbox::Status { json })) => sandbox::status(root, json)?,
        Some(Command::Sandbox(Sandbox::Preflight { check, json })) => {
            sandbox::preflight(root, &check, json)?
        }
        Some(Command::Sandbox(Sandbox::Check)) => {
            doctor::check_sandbox()?;
            #[cfg(windows)]
            println!("Windows MXC · Windows PowerShell · offline");
            #[cfg(target_os = "linux")]
            println!("Linux Bubblewrap · /bin/sh · offline");
            println!(
                "Sandbox checks passed. Desktop writes, private reads and network access were blocked. A temporary project edit succeeded."
            );
        }
        Some(Command::Sandbox(Sandbox::Tools(tools))) => toolchains::run(root, &tools)?,
        Some(Command::Agent(agent)) => agent::run(project.root, agent).await?,
        #[cfg(feature = "learning")]
        Some(Command::Queue(queue)) => queue::run(root, queue).await?,
        #[cfg(feature = "learning")]
        Some(Command::Pack(pack)) => println!("{}", pack::output(root, &pack)?),
        #[cfg(feature = "learning")]
        Some(Command::Eval(eval)) => println!("{}", eval::output(root, &eval).await?),
    }
    Ok(())
}

/// Print help to stdout and usage errors to stderr. Arguments can hold control
/// characters, so escape them before they reach the terminal.
fn explain(error: &clap::Error) -> ExitCode {
    let text = output::clean(&ievolve_runtime::mask_tokens(&error.render().to_string()));
    // The reader may have closed the pipe, for example `ievolve --help | head`.
    let _ = if error.use_stderr() {
        io::stderr().write_all(text.as_bytes())
    } else {
        io::stdout().write_all(text.as_bytes())
    };
    u8::try_from(error.exit_code()).map_or(ExitCode::FAILURE, ExitCode::from)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let note = legacy::note(&args);
    let cli = match args::parse(args) {
        Ok(cli) => cli,
        Err(error) => return explain(&error),
    };
    if let Some(note) = note {
        // Standard output holds only results.
        let _ = writeln!(io::stderr(), "{note}");
    }
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => match error.downcast_ref::<clap::Error>() {
            Some(error) => explain(error),
            None => {
                eprintln!("{error}");
                if error.is::<question::Interrupted>() {
                    ExitCode::from(interactive::INTERRUPTED)
                } else {
                    ExitCode::FAILURE
                }
            }
        },
    }
}
