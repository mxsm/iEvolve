//! Rewrites earlier command lines to the current form before parsing.
//! Support for the earlier forms ends when this module is removed.

use std::ffi::{OsStr, OsString};

/// Count the leading options that can come before any command.
pub(super) fn globals(args: &[OsString]) -> usize {
    args.as_chunks::<2>()
        .0
        .iter()
        .take_while(|[flag, _]| flag == "--project" || flag == "--cd" || flag == "-C")
        .count()
        * 2
}

pub(super) fn rewrite(args: Vec<OsString>) -> Vec<OsString> {
    current(&args).map_or(args, |(args, _)| args)
}

/// What to use from now on. It is fixed text, because arguments can hold
/// private paths and prompts.
pub(super) fn note(args: &[OsString]) -> Option<String> {
    let (_, forms) = current(args)?;
    let (old, new) = forms?;
    Some(format!(
        "Note: `{old}` still works, but the current form is `{new}`."
    ))
}

type Forms = (&'static str, &'static str);

/// The arguments in the current form, and both forms if the command changed.
fn current(args: &[OsString]) -> Option<(Vec<OsString>, Option<Forms>)> {
    let (leading, rest) = args.split_at(globals(args));
    let [command, rest @ ..] = rest else {
        return None;
    };
    let json = rest.first().is_some_and(|arg| arg == "--json");
    let (rewritten, forms) = match command.to_str() {
        // Leave other uses of the word to the parser, which rejects them.
        Some("tui") if rest.first().is_none_or(|arg| dashed(arg)) => match interface(rest) {
            Some(resumed) => (
                resumed,
                Some(("ievolve tui --session", "ievolve resume <session-id>")),
            ),
            None => (rest.to_vec(), Some(("ievolve tui", "ievolve"))),
        },
        Some("run") if json => match review(rest) {
            Some(review) => (
                review,
                Some(("ievolve run --json \"/review\"", "ievolve review --json")),
            ),
            None => (
                words(&["exec", "--no-stdin"], guarded(rest)),
                Some(("ievolve run --json", "ievolve exec --json")),
            ),
        },
        Some("run") => (
            words(&["exec"], rest.to_vec()),
            Some(("ievolve run", "ievolve exec")),
        ),
        Some("resume") if json => (
            words(&["exec", "resume", "--no-stdin"], guarded(rest)),
            Some(("ievolve resume --json", "ievolve exec resume --json")),
        ),
        Some("auth") => {
            let rest = match rest {
                [provider, rest @ ..] if provider == "openai" => rest,
                rest => rest,
            };
            (
                words(&["login"], rest.to_vec()),
                Some(("ievolve auth openai", "ievolve login")),
            )
        }
        Some("agent") if rest.len() > 2 => (words(&["agent"], guarded(rest)), None),
        _ => return None,
    };
    Some(([leading.to_vec(), rewritten].concat(), forms))
}

fn dashed(arg: &OsStr) -> bool {
    arg.as_encoded_bytes().starts_with(b"-")
}

fn words(command: &[&str], rest: Vec<OsString>) -> Vec<OsString> {
    command.iter().map(OsString::from).chain(rest).collect()
}

/// `tui --session ID` becomes `resume ID`. Other options stay the same.
fn interface(options: &[OsString]) -> Option<Vec<OsString>> {
    let (pairs, _) = options.as_chunks::<2>();
    let at = pairs.iter().position(|[flag, _]| flag == "--session")?;
    let mut rest = options.to_vec();
    let session = rest.drain(at * 2..at * 2 + 2).skip(1).collect::<Vec<_>>();
    Some(words(&["resume"], [session, rest].concat()))
}

/// The goal always came last and could start with a dash or match a command.
fn guarded(args: &[OsString]) -> Vec<OsString> {
    let mut args = args.to_vec();
    let Some(goal) = args.last().and_then(|goal| goal.to_str()) else {
        return args;
    };
    let option = goal.starts_with("--") || matches!(goal, "-h" | "-V");
    if (goal.starts_with('-') && !option) || matches!(goal, "resume" | "help") {
        args.insert(args.len() - 1, "--".into());
    }
    args
}

/// `run --json "/review …"` becomes `review --json …`. An invalid target stays
/// with `exec`, which refuses to send it to an agent.
fn review(args: &[OsString]) -> Option<Vec<OsString>> {
    let (goal, options) = args.split_last()?;
    let goal = goal.to_str().filter(|s| !s.contains(char::is_control))?;
    let target = match goal.split_whitespace().collect::<Vec<_>>().as_slice() {
        ["/review"] => vec![],
        ["/review", "branch", branch, base] => vec!["--branch", *branch, "--base", *base],
        ["/review", "commit", id] => vec!["--commit", *id],
        _ => return None,
    };
    let mut options = options.to_vec();
    // A review is always read-only, so the new command has no mode option.
    if let Some(at) = options
        .windows(2)
        .position(|pair| pair[0] == "--mode" && pair[1] == "read-only")
    {
        options.drain(at..at + 2);
    }
    Some(words(
        &["review"],
        [options, target.into_iter().map(OsString::from).collect()].concat(),
    ))
}
