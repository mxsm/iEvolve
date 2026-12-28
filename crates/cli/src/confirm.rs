//! Every confirmation of a management command. Only a person at a terminal can answer.

use std::{
    error::Error,
    io::{self, BufRead, IsTerminal, Write},
};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

pub(super) fn attended() -> bool {
    io::stdin().is_terminal() && io::stderr().is_terminal()
}

/// Read one line without its line ending. Return nothing at the end of the input.
pub(super) fn line(mut input: impl BufRead) -> io::Result<Option<String>> {
    let mut line = String::new();
    if input.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    if let Some(body) = line.strip_suffix('\n') {
        line.truncate(body.strip_suffix('\r').unwrap_or(body).len());
    }
    Ok(Some(line))
}

/// Show what is about to happen and stop unless the user agrees.
pub(super) fn confirm(notice: &str, scope: &str) -> Result {
    agreed(ask(notice, scope)?)
}

/// Require the whole word for a choice with a wide effect.
pub(super) fn confirm_typed(notice: &str, scope: &str) -> Result {
    agreed(answer(
        notice,
        &format!("Allow this for {scope}? Type yes to confirm [no] "),
        |text| text == "yes",
    )?)
}

/// Ask a question where no is an ordinary answer.
pub(super) fn ask(notice: &str, scope: &str) -> Result<bool> {
    answer(notice, &format!("Allow this for {scope}? [y/N] "), yes)
}

fn yes(text: &str) -> bool {
    ["y", "yes"].contains(&text.trim().to_ascii_lowercase().as_str())
}

fn agreed(yes: bool) -> Result {
    if yes {
        Ok(())
    } else {
        Err("Nothing changed.".into())
    }
}

fn answer(notice: &str, question: &str, accepts: impl Fn(&str) -> bool) -> Result<bool> {
    eprintln!("{notice}");
    if !attended() {
        return Err("An interactive terminal is required to confirm this.".into());
    }
    eprint!("{question}");
    io::stderr().flush()?;
    Ok(line(io::stdin().lock())?.is_some_and(|text| accepts(&text)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clear_yes_agrees() {
        for text in ["y", "Y", "yes", " Yes "] {
            assert!(yes(text), "{text:?}");
        }
        for text in ["", "n", "no", "yep", "y y", "ok"] {
            assert!(!yes(text), "{text:?}");
        }
    }

    #[test]
    fn a_line_loses_only_its_ending() -> io::Result<()> {
        assert_eq!(line(&b" yes \r\n"[..])?.as_deref(), Some(" yes "));
        assert_eq!(line(&b"yes"[..])?.as_deref(), Some("yes"));
        assert_eq!(line(io::empty())?, None);
        Ok(())
    }
}
