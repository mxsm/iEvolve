//! Every command and option, defined once. Help and usage errors come from here.

use crate::legacy;
use clap::{
    Args, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum,
    builder::{NonEmptyStringValueParser, PossibleValuesParser, TypedValueParser},
    error::{ContextKind, ContextValue, ErrorKind},
    parser::ValueSource,
};
use ievolve_core::Check;
use ievolve_tui::{Language, Motion, Screen, Theme};
use std::{ffi::OsString, path::PathBuf};

const MAX_CHECKS: usize = 64;

#[derive(Debug, Parser)]
#[command(
    name = "ievolve",
    version,
    about = "Local-first agent harness that verifies its changes",
    override_usage = "ievolve [OPTIONS] [PROMPT]\n       ievolve [OPTIONS] <COMMAND> [ARGS]",
    after_help = "Without a command, ievolve opens the interactive interface.\n\
                  Put a one-word prompt that looks like a command after --, for example: ievolve -- review",
    subcommand_negates_reqs = true
)]
pub(super) struct Cli {
    #[command(flatten)]
    pub open: Open,
    /// Run one task without the interface, the same as exec
    #[arg(short, long)]
    print: bool,
    /// Continue the latest session in this project
    #[arg(short = 'c', long = "continue")]
    latest: bool,
    /// Continue this session. Without an ID, choose from a list
    #[arg(
        short,
        long,
        value_name = "SESSION",
        num_args = 0..=1,
        default_missing_value = "",
        conflicts_with = "latest"
    )]
    resume: Option<String>,
    #[command(flatten)]
    pub location: Location,
    #[command(subcommand)]
    pub command: Option<Command>,
}

impl Cli {
    /// `-c` and `-r` mean the same as the `resume` command.
    fn resumed(self) -> Self {
        let mut open = self.open;
        let mut session = self.resume.filter(|id| !id.is_empty());
        if self.latest {
            session = open.prompt.take();
        }
        Self {
            open: Open::default(),
            command: Some(Command::Resume(Box::new(Resume {
                session,
                last: self.latest,
                all: false,
                open,
            }))),
            latest: false,
            resume: None,
            ..self
        }
    }
}

#[derive(Debug, Args)]
#[command(next_help_heading = "Project")]
pub(super) struct Location {
    /// Change to this directory first. Other relative paths start from it
    #[arg(short = 'C', long = "cd", value_name = "DIR", global = true)]
    pub directory: Option<PathBuf>,
    /// Use this ancestor of the current directory as the project
    #[arg(long, value_name = "ANCESTOR", global = true)]
    pub project: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub(super) enum Command {
    /// Run one task without the interface and exit
    #[command(visible_alias = "e")]
    Exec(Box<Exec>),
    /// Open the interface on an earlier session
    Resume(Box<Resume>),
    /// Copy a session and its project into a new folder
    Fork(Fork),
    /// Review changes in an isolated session without tools
    Review(Review),
    /// Restore the project and conversation to before a message
    Undo(Undo),
    /// Save an OpenAI key in the system credential store
    Login(Login),
    /// Remove the saved OpenAI key
    Logout,
    /// Check the key, project access, sandbox and terminal
    Doctor,
    /// Print a completion script for a shell
    Completion(Completion),
    /// Add an entry to project memory
    Remember(Remember),
    /// Inspect and change project memory
    Memory(Memory),
    /// Control which external services this project can reach
    #[command(subcommand)]
    Egress(Egress),
    /// Manage tools from MCP servers
    #[command(subcommand)]
    Mcp(Mcp),
    /// Check the sandbox and choose which folders its commands can read
    #[command(subcommand)]
    Sandbox(Sandbox),
    /// Hand a task to DSH, Codex or Pi on an isolated copy
    #[command(subcommand)]
    Agent(Agent),
    /// Control the evidence kept for learning
    #[command(subcommand)]
    Evidence(Evidence),
    /// Print the model requests of a session
    Watch(Watch),
    /// Print the recorded events of a session
    Events(Events),
    /// Control background learning
    #[cfg(feature = "learning")]
    #[command(subcommand)]
    Queue(Queue),
    /// Check, approve and withdraw capability packs
    #[cfg(feature = "learning")]
    #[command(subcommand, after_help = PACK_HELP)]
    Pack(Pack),
    /// Compare capability packs on held-out tasks
    #[cfg(feature = "learning")]
    #[command(subcommand)]
    Eval(Eval),
}

/// What the agent may do without asking
#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub(super) enum Mode {
    /// Inspect files only
    ReadOnly,
    /// Ask before each edit and command
    Ask,
    /// Edit files and run sandboxed commands without asking
    Auto,
    /// Propose a plan without changing files
    Plan,
}

#[derive(Debug, Default, Args)]
pub(super) struct Model {
    /// Choose the model
    #[arg(short, long, value_name = "NAME", value_parser = NonEmptyStringValueParser::new())]
    pub model: Option<String>,
    /// Choose the reasoning effort
    #[arg(long, value_name = "LEVEL", value_parser = NonEmptyStringValueParser::new())]
    pub effort: Option<String>,
}

/// The choices for a task, the same in the interface and in `exec`.
#[derive(Debug, Default, Args)]
pub(super) struct Launch {
    #[command(flatten)]
    pub model: Model,
    /// Set what the agent may do without asking [default: ask in a new session of the interface, otherwise read-only]
    #[arg(long, visible_alias = "mode", value_name = "MODE", value_enum)]
    pub permission_mode: Option<Mode>,
    /// Require isolated commands regardless of approval mode (the only supported policy)
    #[arg(long, value_name = "MODE", value_parser = [ievolve_runtime::SANDBOX_MODE])]
    pub sandbox_mode: Option<String>,
    /// Plan first. Add --permission-mode ask to confirm each command as well
    #[arg(long)]
    pub plan: bool,
    /// Attach this PNG or JPEG to the first message. Repeat for a second one
    #[arg(short, long, value_name = "FILE")]
    pub image: Vec<PathBuf>,
    /// Keep this project path unchanged. Repeat for more paths
    #[arg(long, value_name = "PATH", value_parser = denied, allow_hyphen_values = true)]
    pub deny_write: Vec<PathBuf>,
    /// Require a native command to pass (Windows PowerShell or POSIX sh). Repeat for more checks
    #[arg(long, value_name = "NAME=COMMAND", value_parser = check, allow_hyphen_values = true)]
    pub check: Vec<Check>,
    /// Drop a check given earlier in the session. Repeat for more names
    #[arg(long, value_name = "NAME", value_parser = check_name, allow_hyphen_values = true)]
    pub remove_check: Vec<String>,
    /// Ignore capability packs
    #[arg(long)]
    pub without_packs: bool,
    #[command(flatten)]
    pub limits: Limits,
    #[command(flatten)]
    pub record: Record,
}

#[derive(Debug, Default, Args)]
pub(super) struct Open {
    /// Send this message when the interface opens
    #[arg(value_name = "PROMPT", value_parser = prompt)]
    pub prompt: Option<String>,
    #[command(flatten)]
    pub launch: Launch,
    /// Set the interface language to en or zh-CN
    #[arg(long, value_name = "LANGUAGE", value_parser = language)]
    pub lang: Option<Language>,
    /// Set the colors
    #[arg(long, value_name = "THEME", value_parser = theme())]
    pub theme: Option<Theme>,
    /// Turn animation on or off
    #[arg(long, value_name = "MOTION", value_parser = motion())]
    pub motion: Option<Motion>,
    /// Keep the conversation in the history of the terminal, as by default
    #[arg(long, conflicts_with = "fullscreen")]
    pub no_alt_screen: bool,
    /// Use the whole terminal and restore it on exit
    #[arg(long)]
    pub fullscreen: bool,
}

impl Open {
    /// The conversation stays in the history of the terminal, unless a flag or
    /// the choice that `/tui` has saved says otherwise. Flags win.
    pub(super) fn screen(&self, keeps_history: Option<bool>) -> Screen {
        let history = !self.fullscreen && keeps_history.unwrap_or(true);
        if self.no_alt_screen || history {
            Screen::Scrollback
        } else {
            Screen::Full
        }
    }
}

#[derive(Debug, Default, Args)]
pub(super) struct Record {
    /// Save private model input and output to a new file
    #[cfg(feature = "live")]
    #[arg(long = "record", value_name = "FILE", hide = true)]
    path: Option<PathBuf>,
}

impl Record {
    pub(super) fn path(&self) -> Option<&std::path::Path> {
        #[cfg(feature = "live")]
        return self.path.as_deref();
        #[cfg(not(feature = "live"))]
        None
    }
}

/// How a task without the interface prints its result
#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub(super) enum Format {
    /// Print only the final answer. Progress goes to standard error
    Text,
    /// Print one object when the task ends
    Json,
    /// Print each event on its own line
    StreamJson,
}

#[derive(Debug, Args)]
pub(super) struct Output {
    /// Choose the format of standard output [default: text]
    #[arg(long, value_name = "FORMAT", value_enum, conflicts_with = "json")]
    output_format: Option<Format>,
    /// Print each event on its own line, the same as --output-format stream-json
    #[arg(long)]
    json: bool,
    /// Also save the final answer to this file
    #[arg(short = 'o', long = "output", value_name = "FILE")]
    pub file: Option<PathBuf>,
}

impl Output {
    pub(super) fn format(&self) -> Format {
        match self.output_format {
            Some(format) => format,
            None if self.json => Format::StreamJson,
            None => Format::Text,
        }
    }
}

/// Which session a command continues
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Target {
    Latest,
    Session(SessionId),
}

#[derive(Debug, Args)]
#[command(
    override_usage = "ievolve resume [OPTIONS] <SESSION> [PROMPT]\n       \
                      ievolve resume [OPTIONS] --last [PROMPT]\n       \
                      ievolve resume [OPTIONS] [--all]"
)]
pub(super) struct Resume {
    /// The first characters of a session ID. Without one, choose from a list
    #[arg(value_name = "SESSION")]
    session: Option<String>,
    /// Open the latest session in this project
    #[arg(long, conflicts_with = "all")]
    last: bool,
    /// List the sessions of other projects as well
    #[arg(long, conflicts_with = "session")]
    pub all: bool,
    #[command(flatten)]
    pub open: Open,
}

impl Resume {
    pub(super) fn target(&self) -> Option<Target> {
        target(self.last, self.session.as_deref())
    }
}

/// Parsing has already checked the ID.
fn target(last: bool, id: Option<&str>) -> Option<Target> {
    match id {
        _ if last => Some(Target::Latest),
        Some(id) => Some(Target::Session(SessionId(id.into()))),
        None => None,
    }
}

/// With `--last`, the first argument is the prompt.
fn settle(
    last: bool,
    id: &mut Option<String>,
    text: &mut Option<String>,
) -> Result<(), clap::Error> {
    let invalid = |name: &str, value: &str, reason: &str| {
        usage(format!("invalid value '{value}' for '{name}': {reason}"))
    };
    if !last {
        return match id {
            Some(id) => session(id)
                .map(drop)
                .map_err(|reason| invalid("<SESSION>", id, reason)),
            None => Ok(()),
        };
    }
    if id.is_some() && text.is_some() {
        return Err(usage(
            "--last already chooses the session. Leave out its ID",
        ));
    }
    if let Some(first) = id.take() {
        prompt(&first).map_err(|reason| invalid("[PROMPT]", &first, reason))?;
        *text = Some(first);
    }
    Ok(())
}

#[derive(Debug, Default, Args)]
pub(super) struct Limits {
    /// Stop when the estimated cost reaches this amount in USD
    #[arg(long, value_name = "AMOUNT", value_parser = dollars, allow_negative_numbers = true)]
    pub max_usd: Option<u64>,
    /// Stop after this many model turns
    #[arg(long, value_name = "COUNT", value_parser = turns, allow_negative_numbers = true)]
    pub max_turns: Option<u32>,
    /// Stop after this many seconds
    #[arg(long, value_name = "SECONDS", value_parser = seconds, allow_negative_numbers = true)]
    pub max_seconds: Option<u64>,
    /// Stop after this many tokens
    #[arg(long, value_name = "COUNT", value_parser = tokens, allow_negative_numbers = true)]
    pub max_tokens: Option<u64>,
}

impl Limits {
    pub(super) fn resolve(&self) -> ievolve_runtime::Limits {
        let mut limits = ievolve_runtime::DEFAULT_LIMITS;
        limits.usd_micros = self.max_usd.unwrap_or(limits.usd_micros);
        limits.turns = self.max_turns.unwrap_or(limits.turns);
        limits.seconds = self.max_seconds.unwrap_or(limits.seconds);
        limits.tokens = self.max_tokens.unwrap_or(limits.tokens);
        limits
    }
}

#[derive(Debug)]
pub(super) enum Exec {
    New(Task),
    Resume(ExecResume),
}

#[derive(Debug, Subcommand)]
enum ExecCommand {
    /// Send a follow-up to an earlier session
    Resume(ExecResume),
}

// A derived `Option<Task>` stays empty because `Task` contains other groups.
impl Args for Exec {
    fn augment_args(command: clap::Command) -> clap::Command {
        ExecCommand::augment_subcommands(Task::augment_args(command))
            .subcommand_required(false)
            .subcommand_negates_reqs(true)
            .override_usage(
                "ievolve exec [OPTIONS] [PROMPT]\n       \
                 ievolve exec resume [OPTIONS] <SESSION | --last> [PROMPT]",
            )
            .after_help(
                "Text piped into the command follows the prompt, or becomes the prompt when none is given.\n\
                 Exit codes: 0 done, 1 failed or not verified, 2 wrong arguments, 130 interrupted.",
            )
    }
    fn augment_args_for_update(command: clap::Command) -> clap::Command {
        Self::augment_args(command)
    }
}

impl FromArgMatches for Exec {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        if matches.subcommand().is_none() {
            return Task::from_arg_matches(matches).map(Self::New);
        }
        let ExecCommand::Resume(resume) = ExecCommand::from_arg_matches(matches)?;
        Ok(Self::Resume(resume))
    }
    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

#[derive(Debug, Args)]
#[command(override_usage = "ievolve exec resume [OPTIONS] <SESSION | --last> [PROMPT]")]
pub(super) struct ExecResume {
    /// The first characters of the session ID
    #[arg(value_name = "SESSION", required_unless_present = "last")]
    session: Option<String>,
    /// Continue the latest session in this project
    #[arg(long)]
    last: bool,
    #[command(flatten)]
    pub task: Task,
    /// Review the saved plan, confirm it once and carry it out
    #[arg(long, conflicts_with = "plan")]
    pub approve_plan: bool,
}

impl ExecResume {
    pub(super) fn target(&self) -> Option<Target> {
        target(self.last, self.session.as_deref())
    }
}

#[derive(Debug, Args)]
#[command(long_about = "Copy a session and its project into a new folder.\n\n\
                  The copy is a separate project. Its files, conversation and later changes no \
                  longer affect the original. It starts without permission to use the network, \
                  so grant access there before you continue with a cloud model.")]
pub(super) struct Fork {
    /// The first characters of the session ID
    #[arg(value_name = "SESSION", value_parser = session)]
    pub session: SessionId,
    /// The folder to create [default: PROJECT-fork beside the project]
    #[arg(value_name = "DIRECTORY")]
    pub directory: Option<PathBuf>,
    /// Copy the state before this message instead of the present one
    #[arg(long, value_name = "MESSAGE", value_parser = message, allow_negative_numbers = true)]
    pub before: Option<usize>,
}

#[derive(Debug, Args)]
pub(super) struct Task {
    /// The task for the agent. Use - to read it from standard input
    #[arg(value_name = "PROMPT", value_parser = prompt)]
    pub prompt: Option<String>,
    #[command(flatten)]
    pub output: Output,
    /// Leave standard input alone, as earlier versions did
    #[arg(long, hide = true)]
    pub no_stdin: bool,
    #[command(flatten)]
    pub launch: Launch,
    /// Allow sandboxed commands without file changes
    #[arg(long, hide = true, conflicts_with = "permission_mode")]
    pub sandbox: bool,
}

#[derive(Debug, Args)]
pub(super) struct Review {
    /// Review this branch instead of uncommitted changes
    #[arg(long, value_name = "NAME", requires = "base")]
    pub branch: Option<String>,
    /// Compare the branch with this one
    #[arg(long, value_name = "NAME", requires = "branch")]
    pub base: Option<String>,
    /// Review a single commit
    #[arg(long, value_name = "ID", conflicts_with = "branch")]
    pub commit: Option<String>,
    #[command(flatten)]
    pub output: Output,
    #[command(flatten)]
    pub model: Model,
    #[command(flatten)]
    pub limits: Limits,
    #[command(flatten)]
    pub record: Record,
}

#[derive(Debug, Args)]
pub(super) struct Undo {
    /// The first characters of the session ID
    #[arg(value_name = "SESSION", value_parser = session)]
    pub session: SessionId,
    /// The number of the message to go back to
    #[arg(value_name = "MESSAGE", value_parser = message)]
    pub message: usize,
}

#[derive(Debug, Args)]
#[command(after_help = "Without an option, paste the key at the prompt. It stays hidden.")]
pub(super) struct Login {
    /// Read the key from standard input
    #[arg(long, conflicts_with = "from_file")]
    pub with_api_key: bool,
    /// Read the key from this file
    #[arg(long, value_name = "FILE")]
    pub from_file: Option<PathBuf>,
    // Accepted only to explain the mistake without repeating the key.
    #[arg(hide = true)]
    given: Vec<OsString>,
}

#[derive(Debug, Args)]
#[command(after_help = "\
Load it from the startup file of your shell, for example:
  ievolve completion bash > ~/.local/share/bash-completion/completions/ievolve
  ievolve completion powershell | Out-String | Invoke-Expression")]
pub(super) struct Completion {
    #[arg(value_name = "SHELL", value_enum)]
    pub name: clap_complete::Shell,
}

pub(super) fn completion(
    shell: clap_complete::Shell,
    out: &mut dyn std::io::Write,
) -> std::io::Result<()> {
    // Generating straight into a closed pipe would panic.
    let mut script = Vec::new();
    clap_complete::generate(shell, &mut Cli::command(), "ievolve", &mut script);
    out.write_all(&script)
}

#[derive(Debug, Args)]
pub(super) struct Watch {
    /// The first characters of the session ID
    #[arg(value_name = "SESSION", value_parser = session)]
    pub session: SessionId,
    /// Print one JSON request per line. Always required for now
    #[arg(long, required = true)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub(super) struct Events {
    /// The first characters of the session ID
    #[arg(value_name = "SESSION", value_parser = session)]
    pub session: SessionId,
    /// Print one JSON event per line. Always required for now
    #[arg(long, required = true)]
    pub json: bool,
    /// Include only host timing records, without tool or message content
    #[arg(long)]
    pub timings: bool,
    /// Print external worker progress and host check outcomes without raw details
    #[arg(long, conflicts_with = "timings")]
    pub progress: bool,
    /// Print only events after this sequence number. Use 0 for all
    #[arg(long, value_name = "SEQUENCE", value_parser = sequence, allow_negative_numbers = true)]
    pub after: u64,
}

#[derive(Debug, Args)]
pub(super) struct Remember {
    /// A sentence, or "topic | scope | cues | requirement"
    #[arg(
        value_name = "ENTRY",
        required = true,
        trailing_var_arg = true,
        allow_hyphen_values = true
    )]
    pub entry: Vec<String>,
}

#[derive(Debug, Args)]
pub(super) struct Memory {
    #[command(subcommand)]
    pub command: Option<MemoryCommand>,
}

#[derive(Debug, Subcommand)]
pub(super) enum MemoryCommand {
    /// Show all entries. This is the default
    List,
    /// Print every entry as JSON lines, with candidates and earlier versions
    Export,
    /// Show whether recall and sharing are on
    Status,
    /// Turn recall on
    On,
    /// Turn recall off
    Off,
    /// Show one entry
    Show(Entry),
    /// Show an entry with its evidence
    Source(Entry),
    /// List the entries that a session loaded and used
    Used {
        #[arg(value_name = "SESSION")]
        session: String,
    },
    /// Load an entry in every session
    Pin(Entry),
    /// Stop loading an entry in every session
    Unpin(Entry),
    /// Never send an entry to a cloud model
    Local(Entry),
    /// Propose an entry based on evidence
    Candidate {
        #[arg(value_name = "EVIDENCE_ID", value_parser = id)]
        evidence: i64,
        #[arg(
            value_name = "ENTRY",
            required = true,
            trailing_var_arg = true,
            allow_hyphen_values = true
        )]
        entry: Vec<String>,
    },
    /// Accept an entry, or say that it is still true today
    Confirm(Entry),
    /// Keep an entry next to the one that it conflicts with
    Keep(Entry),
    /// Replace the text of an entry
    Correct {
        #[arg(value_name = "ID", value_parser = id)]
        id: i64,
        #[arg(
            value_name = "ENTRY",
            required = true,
            trailing_var_arg = true,
            allow_hyphen_values = true
        )]
        entry: Vec<String>,
    },
    /// Set a detail of an entry. Use none to clear it
    Set {
        #[arg(value_name = "ID", value_parser = id)]
        id: i64,
        #[arg(value_name = "FIELD", value_parser = ["kind", "except", "until", "when", "check"])]
        field: String,
        #[arg(
            value_name = "VALUE",
            required = true,
            trailing_var_arg = true,
            allow_hyphen_values = true
        )]
        value: Vec<String>,
    },
    /// Check whether an entry still holds
    Check(Entry),
    /// Mark a to-do as finished
    Done(Entry),
    /// Delete an entry and its evidence after confirmation
    Delete(Entry),
    /// List proposals from background learning
    #[cfg(feature = "learning")]
    Candidates,
    /// Accept proposals
    #[cfg(feature = "learning")]
    ConfirmProposal(Proposals),
    /// Accept a proposal with your own text
    #[cfg(feature = "learning")]
    EditProposal {
        #[arg(value_name = "ID", value_parser = id)]
        id: i64,
        /// The text to save
        #[arg(long, value_name = "ENTRY", required = true, num_args = 1.., allow_hyphen_values = true)]
        confirm: Vec<String>,
    },
    /// Decline proposals
    #[cfg(feature = "learning")]
    IgnoreProposal(Proposals),
    /// Undo everything that a batch of proposals changed
    #[cfg(feature = "learning")]
    UndoBatch {
        #[arg(value_name = "BATCH", value_parser = id)]
        batch: i64,
    },
}

#[derive(Debug, Args)]
pub(super) struct Entry {
    #[arg(value_name = "ID", value_parser = id)]
    pub id: i64,
}

#[cfg(feature = "learning")]
#[derive(Debug, Args)]
pub(super) struct Proposals {
    #[arg(value_name = "ID", required = true, value_parser = id)]
    pub ids: Vec<i64>,
}

#[cfg(feature = "learning")]
impl Proposals {
    pub(super) fn list(&self) -> String {
        let ids: Vec<_> = self.ids.iter().map(ToString::to_string).collect();
        ids.join(" ")
    }
}

#[derive(Debug, Subcommand)]
pub(super) enum Egress {
    /// Print the current permissions as JSON
    Status,
    /// Print this project's connections as JSON lines
    Log,
    /// Allow a provider and keep the other choices
    Allow(Provider),
    /// Withdraw a provider
    Revoke(Provider),
    /// Clear every external permission
    Local,
    /// Replace the list of allowed services and domains
    Selected {
        /// openai, deepseek, search or an exact public domain
        #[arg(value_name = "NAME", required = true)]
        names: Vec<String>,
    },
    /// Ask on first use of each new provider and domain
    Unrestricted,
}

#[derive(Debug, Args)]
pub(super) struct Provider {
    #[arg(value_name = "PROVIDER", value_parser = ["openai", "deepseek"])]
    pub name: String,
}

#[derive(Debug, Subcommand)]
pub(super) enum Mcp {
    /// List the configured servers and their approvals
    Status,
    /// Connect to a server and list its tools
    Tools {
        #[arg(value_name = "SERVER")]
        server: String,
    },
    /// Approve the current configuration of a server
    Approve {
        #[arg(value_name = "SERVER")]
        server: String,
        /// Environment variables that the server may read
        #[arg(value_name = "ENV")]
        env: Vec<String>,
    },
    /// Withdraw the approval of a server
    Revoke {
        #[arg(value_name = "SERVER")]
        server: String,
    },
    /// Say what a tool can do and how long a call may take
    Rule {
        #[arg(value_name = "SERVER")]
        server: String,
        #[arg(value_name = "TOOL")]
        tool: String,
        #[arg(value_name = "EFFECT", value_parser = ["read", "write", "send", "unknown"])]
        effect: String,
        #[arg(value_name = "SECONDS")]
        seconds: u64,
    },
}

#[derive(Debug, Subcommand)]
pub(super) enum Sandbox {
    /// Show the native command backend, local probes and tool grant status
    Status {
        /// Write a single machine-readable report
        #[arg(long)]
        json: bool,
    },
    /// Inspect permitted verification inputs without running project commands
    Preflight {
        /// Include a native check in the analysis
        #[arg(long, value_name = "NAME=COMMAND", value_parser = check, allow_hyphen_values = true)]
        check: Vec<Check>,
        /// Write a single machine-readable report
        #[arg(long)]
        json: bool,
    },
    /// Test that the sandbox blocks writes, private reads and network access
    Check,
    /// Manage extra folders that sandboxed commands can read
    #[command(subcommand)]
    Tools(Tools),
}

#[derive(Debug, Subcommand)]
pub(super) enum Tools {
    /// Print the folders as JSON
    Status,
    /// Replace the folders after confirmation
    Set {
        #[arg(value_name = "FOLDER", required = true)]
        folders: Vec<String>,
    },
    /// Remove all folders
    Clear,
}

#[derive(Debug, Subcommand)]
pub(super) enum Agent {
    /// Run a task with DSH
    Dsh(Dsh),
    /// Run a task with Codex
    Codex(Codex),
    /// Run a task with Pi and a local model
    Pi(Delegate),
    /// Continue a saved run from its last changes
    Continue(Recover),
    /// Start a saved run again
    Restart(Recover),
    /// Inspect file publication without rerunning the agent
    Status {
        #[arg(value_name = "RUN")]
        run: String,
    },
    /// Delete the receipt and saved edits of a run
    Delete {
        #[arg(value_name = "RUN")]
        run: String,
    },
}

#[derive(Debug, Args)]
pub(super) struct Delegate {
    /// The folder that contains the agent's Linux program
    #[arg(value_name = "FOLDER")]
    pub folder: String,
    /// The task for the agent. Put a goal that starts with a dash after --
    #[arg(value_name = "GOAL")]
    pub goal: String,
    /// Stop after this many seconds, up to 3600 [default: 300]
    #[arg(long, value_name = "SECONDS", value_parser = clap::value_parser!(u64).range(1..=3600))]
    pub max_seconds: Option<u64>,
    /// Require a native command to pass (Windows PowerShell or POSIX sh). Repeat for more checks
    #[arg(long, value_name = "NAME=COMMAND", value_parser = check, allow_hyphen_values = true)]
    pub check: Vec<Check>,
    #[command(flatten)]
    pub record: Record,
}

#[derive(Debug, Args)]
pub(super) struct Dsh {
    #[command(flatten)]
    pub task: Delegate,
    /// Offer iEvolve's own MCP tools to the agent
    #[arg(long)]
    pub task_mcp: bool,
    /// Use the DeepSeek account in this private profile
    #[arg(long, value_name = "FOLDER", requires = "max_requests")]
    pub dsh_home: Option<PathBuf>,
    /// Allow up to this many paid model requests, at most 8
    #[arg(long, value_name = "COUNT", requires = "dsh_home", value_parser = requests())]
    pub max_requests: Option<u32>,
}

#[derive(Debug, Args)]
pub(super) struct Codex {
    #[command(flatten)]
    pub task: Delegate,
    /// Offer iEvolve's own MCP tools to the agent
    #[arg(long)]
    pub task_mcp: bool,
    /// Allow up to this many paid model requests, at most 8
    #[arg(long, value_name = "COUNT", value_parser = requests())]
    pub max_requests: u32,
}

#[derive(Debug, Args)]
pub(super) struct Recover {
    #[arg(value_name = "RUN")]
    pub run: String,
    #[command(flatten)]
    pub record: Record,
}

#[derive(Debug, Subcommand)]
pub(super) enum Evidence {
    /// Show whether collection is on
    Status,
    /// Start collecting after confirmation
    On,
    /// Stop collecting
    Off,
    /// Print all evidence as JSON lines
    Export,
    /// Find evidence by its text
    Search {
        #[arg(value_name = "QUERY", allow_hyphen_values = true)]
        query: String,
    },
}

#[cfg(feature = "learning")]
#[derive(Clone, Copy, Debug, PartialEq, Subcommand)]
pub(super) enum QueueAction {
    /// Show settings, pending jobs and today's spending as JSON
    Status,
    /// Turn background work on after confirmation
    On,
    /// Turn background work off and revoke its cloud access
    Off,
    /// Stop after the current step
    Pause,
    /// Allow work to continue
    Resume,
    /// Discard pending work after confirmation
    Clear,
    /// Let background work use OpenAI after confirmation
    AllowCloud,
    /// Stop background work from using OpenAI
    RevokeCloud,
    /// Merge recent evidence into memory proposals now
    Consolidate,
    /// Examine one session now
    Retrospect,
    /// Print past examinations as JSON
    Reviews,
    /// Replay proposed triggers on recent commits
    History,
    /// Practice one proposal on disposable copies
    Practice,
    /// List proposals ready for review
    Proposals,
    /// List rejected changes and their reasons
    Rejections,
}

#[cfg(feature = "learning")]
#[derive(Debug, Subcommand)]
pub(super) enum Queue {
    #[command(flatten)]
    Action(QueueAction),
    /// Reject a proposal
    Reject {
        #[arg(value_name = "ID", value_parser = id)]
        id: i64,
        /// One line of up to 500 characters
        #[arg(value_name = "REASON", allow_hyphen_values = true)]
        reason: String,
    },
}

#[cfg(feature = "learning")]
const PACK_HELP: &str = "\
Approve starts a trial for a behavior-verified version (latest by default).
Confirm activates the trial version after it triggers on three distinct tasks.
Both require an interactive terminal and separate decisions for each check and the pack.
Reject an unapproved draft or practiced version. Quote a multiword reason (up to 500 characters).
For a queue proposal, rejection covers all its draft and practiced versions.
Disable suspends the selected version. Rollback restores the previous valid user
approval or clears the selection if none remains. Both need a current selection.
History lists project decisions. List and show compare the latest evaluation
model with the default model without starting another evaluation.";

#[cfg(feature = "learning")]
#[derive(Debug, PartialEq, Subcommand)]
pub(super) enum Pack {
    /// Check the files of a pack without running anything
    Check {
        #[arg(value_name = "FOLDER")]
        folder: PathBuf,
    },
    /// Check a pack and save it as a draft
    Add {
        #[arg(value_name = "FOLDER")]
        folder: PathBuf,
    },
    /// List saved versions
    List,
    /// Show one version
    Show(PackVersion),
    /// Start a trial of a version
    Approve(PackVersion),
    /// Activate the version on trial
    Confirm(PackVersion),
    /// Reject a version that was never approved
    Reject {
        #[command(flatten)]
        pack: PackId,
        #[arg(value_name = "VERSION", value_parser = pack_version)]
        version: u32,
        #[arg(value_name = "REASON", value_parser = reason)]
        reason: String,
    },
    /// Suspend the selected version
    Disable(PackId),
    /// Return to the previous approved version
    Rollback(PackId),
    /// List the decisions about a pack
    History(PackId),
}

#[cfg(feature = "learning")]
#[derive(Debug, PartialEq, Args)]
pub(super) struct PackId {
    #[arg(value_name = "PACK", value_parser = named)]
    pub id: String,
}

#[cfg(feature = "learning")]
#[derive(Debug, PartialEq, Args)]
pub(super) struct PackVersion {
    #[command(flatten)]
    pub pack: PackId,
    /// Use the latest version if this is missing
    #[arg(value_name = "VERSION", value_parser = pack_version, allow_negative_numbers = true)]
    pub version: Option<u32>,
}

#[cfg(feature = "learning")]
#[derive(Debug, Subcommand)]
pub(super) enum Eval {
    /// List tasks without revealing their answers
    List,
    /// Show the metadata of a task
    Show(Entry),
    /// Remove a task from this project
    Remove(Entry),
    /// Compare a pack with frozen memory alone
    Run(EvalRun),
    /// Show the result of a comparison
    Report {
        #[arg(value_name = "PACK", value_parser = named)]
        pack: String,
        /// Show this run instead of the latest
        #[arg(long, value_name = "ID", value_parser = id)]
        run: Option<i64>,
        /// Print the report as JSON
        #[arg(long)]
        json: bool,
    },
    /// Add a task to the catalog
    Add {
        #[arg(value_name = "SPLIT", value_enum)]
        split: SplitArg,
        #[arg(value_name = "CLASS", value_enum)]
        class: ClassArg,
        #[command(subcommand)]
        source: EvalSource,
    },
}

#[cfg(feature = "learning")]
#[derive(Debug, Args)]
pub(super) struct EvalRun {
    #[arg(value_name = "PACK", value_parser = named)]
    pub pack: String,
    /// Choose what to compare [default: B,D]
    #[arg(long, value_name = "ARMS", value_parser = ["B,D", "A,B,C,D"])]
    pub arms: Option<String>,
    #[command(flatten)]
    pub model: Model,
    /// Limit the whole comparison, up to USD 1000 [default: 1]
    #[arg(long, value_name = "AMOUNT", value_parser = dollars, allow_negative_numbers = true)]
    pub max_usd: Option<u64>,
    /// Continue a run by its ID, or use latest
    #[arg(
        long,
        value_name = "RUN",
        value_parser = resumed_run,
        allow_negative_numbers = true,
        conflicts_with_all = ["arms", "model", "effort", "max_usd"]
    )]
    pub resume: Option<ResumedRun>,
}

#[cfg(feature = "learning")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ResumedRun {
    Latest,
    Id(i64),
}

#[cfg(feature = "learning")]
#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub(super) enum SplitArg {
    Practice,
    Holdout,
}

#[cfg(feature = "learning")]
#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub(super) enum ClassArg {
    Positive,
    Negative,
    Regression,
}

#[cfg(feature = "learning")]
#[derive(Debug, Subcommand)]
pub(super) enum EvalSource {
    /// Read the task from a folder
    Folder {
        #[arg(value_name = "FOLDER")]
        folder: PathBuf,
    },
    /// Build the task from a commit
    Commit {
        #[arg(value_name = "COMMIT", value_parser = named)]
        commit: String,
        /// What the agent should achieve
        #[arg(long, value_name = "TEXT", value_parser = named)]
        goal: String,
        /// The command that checks the result
        #[arg(long, value_name = "COMMAND", value_parser = named)]
        command: String,
        #[command(flatten)]
        hidden: Hidden,
    },
    /// Build the task from a message in a session
    Task {
        #[arg(value_name = "SESSION", value_parser = named)]
        session: String,
        #[arg(value_name = "MESSAGE", value_parser = message)]
        message: usize,
        /// Use the check with this name
        #[arg(long, value_name = "NAME", value_parser = named)]
        requirement: Option<String>,
        #[command(flatten)]
        hidden: Hidden,
    },
}

#[cfg(feature = "learning")]
#[derive(Debug, Args)]
pub(super) struct Hidden {
    /// Keep this test from the agent. Repeat for more files
    #[arg(long = "hide", value_name = "TEST", value_parser = named)]
    pub files: Vec<String>,
}

/// A whole session ID or its first characters.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SessionId(String);

impl SessionId {
    pub(super) fn as_str(&self) -> &str {
        &self.0
    }

    pub(super) fn complete(&self) -> bool {
        self.0.len() == 32
    }
}

fn session(text: &str) -> Result<SessionId, &'static str> {
    if !(4..=32).contains(&text.len())
        || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err("Invalid session ID. Use at least its first 4 characters");
    }
    Ok(SessionId(text.into()))
}

fn prompt(text: &str) -> Result<String, &'static str> {
    if text.trim().is_empty() {
        return Err("The prompt is empty");
    }
    Ok(text.into())
}

fn language(tag: &str) -> Result<Language, &'static str> {
    Language::parse(tag).ok_or("Use en or zh-CN")
}

fn theme() -> impl TypedValueParser<Value = Theme> {
    PossibleValuesParser::new(["terminal", "dark", "mono"]).map(|name| match name.as_str() {
        "dark" => Theme::Dark,
        "mono" => Theme::Mono,
        _ => Theme::Terminal,
    })
}

fn motion() -> impl TypedValueParser<Value = Motion> {
    PossibleValuesParser::new(["full", "off"]).map(|name| match name.as_str() {
        "off" => Motion::Off,
        _ => Motion::Full,
    })
}

fn id(text: &str) -> Result<i64, &'static str> {
    digits(text).filter(|n| *n > 0).ok_or("Invalid ID")
}

fn requests() -> impl TypedValueParser<Value = u32> {
    clap::value_parser!(u32).range(1..=8)
}

/// Read exact millionths of a dollar.
fn micros(text: &str) -> Option<u64> {
    let (whole, fractional) = match text.split_once('.') {
        Some((_, "")) => return None,
        Some(pair) => pair,
        None => (text, ""),
    };
    if fractional.len() > 6
        || !whole
            .bytes()
            .chain(fractional.bytes())
            .all(|v| v.is_ascii_digit())
    {
        return None;
    }
    let fraction = format!("{fractional:0<6}").parse::<u64>().ok()?;
    whole
        .parse::<u64>()
        .ok()?
        .checked_mul(1_000_000)?
        .checked_add(fraction)
        .filter(|n| *n > 0)
}

fn dollars(text: &str) -> Result<u64, &'static str> {
    micros(text).ok_or("Invalid limit in USD")
}

/// Accept only ASCII digits. `str::parse` also takes a plus sign.
fn digits<T: std::str::FromStr>(text: &str) -> Option<T> {
    text.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| text.parse().ok())?
}

fn count(text: &str) -> Option<u64> {
    digits(text).filter(|n| *n > 0)
}

fn turns(text: &str) -> Result<u32, &'static str> {
    count(text)
        .and_then(|n| n.try_into().ok())
        .ok_or("Invalid limit on turns")
}

fn seconds(text: &str) -> Result<u64, &'static str> {
    count(text).ok_or("Invalid limit on seconds")
}

fn tokens(text: &str) -> Result<u64, &'static str> {
    count(text).ok_or("Invalid limit on tokens")
}

fn message(text: &str) -> Result<usize, &'static str> {
    digits(text)
        .filter(|n| *n > 0)
        .ok_or("Invalid message number")
}

fn sequence(text: &str) -> Result<u64, &'static str> {
    digits(text).ok_or("Invalid event sequence")
}

fn field(value: &str, limit: usize) -> bool {
    value.len() <= limit && !value.trim().is_empty() && !value.chars().any(char::is_control)
}

fn check(text: &str) -> Result<Check, &'static str> {
    text.split_once('=')
        .filter(|(name, command)| field(name, 512) && field(command, 4096))
        .map(|(name, command)| Check {
            shell: ievolve_core::CheckShell::native(),
            requirement: name.into(),
            command: command.into(),
        })
        .ok_or("Use NAME=COMMAND on one line")
}

fn check_name(text: &str) -> Result<String, &'static str> {
    if text.starts_with("--") || !field(text, 512) {
        return Err("Use the name of a check");
    }
    Ok(text.into())
}

fn denied(text: &str) -> Result<PathBuf, &'static str> {
    use std::path::Component;
    let path = PathBuf::from(text);
    if text.is_empty()
        || text.starts_with("--")
        || !path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return Err("Use a relative path inside the project");
    }
    Ok(path)
}

#[cfg(feature = "learning")]
fn named(text: &str) -> Result<String, &'static str> {
    if text.trim().is_empty() {
        return Err("This value is empty");
    }
    Ok(text.into())
}

#[cfg(feature = "learning")]
fn reason(text: &str) -> Result<String, &'static str> {
    if text.trim().is_empty() || text.contains(char::is_control) {
        return Err("Give the reason on one line");
    }
    Ok(text.into())
}

#[cfg(feature = "learning")]
fn pack_version(text: &str) -> Result<u32, &'static str> {
    digits(text)
        .filter(|n| *n > 0)
        .ok_or("Pack version must be a positive integer")
}

#[cfg(feature = "learning")]
fn resumed_run(text: &str) -> Result<ResumedRun, &'static str> {
    if text == "latest" {
        return Ok(ResumedRun::Latest);
    }
    digits(text)
        .filter(|n| *n > 0)
        .map(ResumedRun::Id)
        .ok_or("Use latest or a positive run ID")
}

/// Report arguments that only make sense together. The task has not started.
pub(super) fn usage(message: impl std::fmt::Display) -> clap::Error {
    Cli::command().error(ErrorKind::ValueValidation, message)
}

pub(super) fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Cli, clap::Error> {
    let args = print(legacy::rewrite(args.into_iter().collect()));
    let first = args[legacy::globals(&args)..]
        .first()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    #[cfg(not(feature = "learning"))]
    if ["queue", "pack", "eval"].contains(&first) {
        return Err(Cli::command().error(
            ErrorKind::InvalidSubcommand,
            format!("'{first}' is not part of this build. Build ievolve with the learning feature to use it."),
        ));
    }
    let mut command = grouped(Cli::command());
    let matches = command
        .try_get_matches_from_mut(std::iter::once("ievolve".into()).chain(args.iter().cloned()))
        .map_err(|error| {
            misspelled(first)
                .or_else(|| unquoted(&error))
                .unwrap_or(error)
        })?;
    misplaced(&mut command, &matches)?;
    let mut cli = Cli::from_arg_matches(&matches).map_err(|error| error.format(&mut command))?;
    if cli.latest || cli.resume.is_some() {
        cli = cli.resumed();
    }
    match &mut cli.command {
        Some(Command::Resume(resume)) => {
            settle(resume.last, &mut resume.session, &mut resume.open.prompt)?;
        }
        Some(Command::Login(login)) if !login.given.is_empty() => {
            return Err(usage(
                "Do not write the key in the command, because shells keep a history. \
                 Run ievolve login and paste it there",
            ));
        }
        Some(Command::Exec(exec)) => {
            if let Exec::Resume(resume) = &mut **exec {
                settle(resume.last, &mut resume.session, &mut resume.task.prompt)?;
            }
        }
        _ => {}
    }
    if cli.print {
        return Err(usage("Write -p as a separate option before the prompt"));
    }
    if cli.command.is_none()
        && !args.iter().any(|arg| arg == "--")
        && let Some(error) = cli.open.prompt.as_deref().and_then(misspelled)
    {
        return Err(error);
    }
    let launch = match &cli.command {
        None => Some(&cli.open.launch),
        Some(Command::Resume(resume)) => Some(&resume.open.launch),
        Some(Command::Exec(exec)) => {
            let (Exec::New(task) | Exec::Resume(ExecResume { task, .. })) = &**exec;
            Some(&task.launch)
        }
        _ => None,
    };
    if let Some(launch) = launch {
        if launch.check.len() > MAX_CHECKS || launch.remove_check.len() > MAX_CHECKS {
            return Err(usage(format!(
                "Use --check and --remove-check at most {MAX_CHECKS} times each"
            )));
        }
        if launch.image.len() > 2 {
            return Err(usage("Use --image at most twice"));
        }
    }
    Ok(cli)
}

const ADVANCED: [&str; 7] = [
    "agent", "evidence", "watch", "events", "queue", "pack", "eval",
];

/// List the commands that most people never need after the others.
fn grouped(command: clap::Command) -> clap::Command {
    let mut list = String::from("Advanced commands:\n");
    for next in command.get_subcommands() {
        if ADVANCED.contains(&next.get_name()) {
            let about = next
                .get_about()
                .map(ToString::to_string)
                .unwrap_or_default();
            list.push_str(&format!("  {:<10}  {about}\n", next.get_name()));
        }
    }
    let notes = command
        .get_after_help()
        .map(ToString::to_string)
        .unwrap_or_default();
    ADVANCED
        .into_iter()
        .fold(command, |command, name| {
            match command.find_subcommand(name) {
                Some(_) => command.mut_subcommand(name, |next| next.hide(true)),
                None => command,
            }
        })
        .after_help(format!("{list}\n{notes}"))
}

/// `ievolve -p` takes the options of `exec`, so parse it as that command.
fn print(mut args: Vec<OsString>) -> Vec<OsString> {
    let start = legacy::globals(&args);
    let end = args.iter().position(|arg| arg == "--");
    let options = args.get(start..end.unwrap_or(args.len()));
    let Some(at) = options
        .unwrap_or_default()
        .iter()
        .position(|arg| arg == "-p" || arg == "--print")
    else {
        return args;
    };
    let command = args[start].to_str().unwrap_or_default();
    if Cli::command().find_subcommand(command).is_some() {
        return args;
    }
    args.remove(start + at);
    let end = end.map_or(args.len(), |end| end - 1);
    let mut options: Vec<_> = args.drain(start..end).collect();
    let named = |names: [&str; 2]| {
        options
            .iter()
            .position(|arg| names.iter().any(|n| arg == n))
    };
    let words = if let Some(at) = named(["-c", "--continue"]) {
        options.remove(at);
        vec!["exec".into(), "resume".into(), "--last".into()]
    } else if let Some(at) = named(["-r", "--resume"]) {
        options.remove(at);
        let id = (at < options.len()).then(|| options.remove(at));
        ["exec", "resume"]
            .map(Into::into)
            .into_iter()
            .chain(id)
            .collect()
    } else {
        vec!["exec".into()]
    };
    args.splice(start..start, words.into_iter().chain(options));
    args
}

/// Every word after the first one of an unquoted prompt looks like a command.
fn unquoted(error: &clap::Error) -> Option<clap::Error> {
    let Some(ContextValue::String(word)) = error.get(ContextKind::InvalidSubcommand) else {
        return None;
    };
    // `ievolve egress nope` is a different mistake and shows the usage of `egress`.
    let Some(ContextValue::StyledStr(usage)) = error.get(ContextKind::Usage) else {
        return None;
    };
    usage
        .to_string()
        .contains("ievolve [OPTIONS] [PROMPT]")
        .then(|| {
            self::usage(format!(
                "Unexpected argument '{word}'. Put quotes around a prompt that has several words"
            ))
        })
}

/// A single word close to a command is more likely a typo than a prompt.
fn misspelled(word: &str) -> Option<clap::Error> {
    if !word
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    let lower = word.to_ascii_lowercase();
    let mut command = Cli::command();
    let (distance, name) = command
        .get_subcommands()
        .map(clap::Command::get_name)
        .chain(["help"])
        .map(|name| (strsim::osa_distance(&lower, name), name))
        .min()?;
    // Two changes turn a short name into an unrelated word.
    let allowed = if name.len() > 4 { 2 } else { 1 };
    if word == name || distance > allowed {
        return None;
    }
    let message = format!(
        "There is no '{word}' command. Did you mean '{name}'?\n\
         To send it as a prompt, run: ievolve -- {word}"
    );
    Some(command.error(ErrorKind::InvalidSubcommand, message))
}

/// Reject options that a command would otherwise ignore silently.
fn misplaced(command: &mut clap::Command, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
    let Some((name, inner)) = matches.subcommand() else {
        return Ok(());
    };
    // Only these commands also run without a subcommand.
    if command.is_subcommand_negates_reqs_set() {
        let ignored = command
            .get_arguments()
            .filter(|arg| !arg.is_global_set())
            .find(|arg| {
                matches.value_source(arg.get_id().as_str()) == Some(ValueSource::CommandLine)
            })
            .map(ToString::to_string);
        if let Some(arg) = ignored {
            return Err(command.error(
                ErrorKind::ArgumentConflict,
                format!("'{arg}' cannot come before the '{name}' command"),
            ));
        }
    }
    match command.find_subcommand_mut(name) {
        Some(next) => misplaced(next, inner),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests;
