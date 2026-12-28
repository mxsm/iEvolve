//! Reads the prompt of a task from the arguments and from piped input.

use crate::args::usage;
use std::{
    error::Error,
    io::{self, IsTerminal, Read},
    sync::mpsc,
    thread,
    time::Duration,
};

const LIMIT: usize = 10 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub(super) struct Prompt {
    pub text: String,
    /// Piped text did not come from the keyboard, so it carries no authority.
    pub piped: bool,
}

/// Combine the prompt with piped input. `-` always reads standard input.
pub(super) fn prompt(given: Option<&str>, skip: bool) -> Result<Prompt, Box<dyn Error>> {
    if given.is_none() && io::stdin().is_terminal() {
        return Err(usage("Give a prompt in quotes, or pipe the text into ievolve exec").into());
    }
    let given = given.filter(|text| *text != "-").map(str::to_owned);
    if let Some(text) = &given
        && (skip || io::stdin().is_terminal())
    {
        return Ok(Prompt {
            text: text.clone(),
            piped: false,
        });
    }
    // A caller can leave an unused pipe open. Explain what the command waits for.
    let (done, waiting) = mpsc::channel::<()>();
    thread::spawn(move || {
        if waiting.recv_timeout(Duration::from_secs(2)) == Err(mpsc::RecvTimeoutError::Timeout) {
            eprintln!("Reading standard input until it ends.");
        }
    });
    let result = combine(given, io::stdin().lock());
    drop(done);
    result
}

fn combine(given: Option<String>, input: impl Read) -> Result<Prompt, Box<dyn Error>> {
    let mut bytes = Vec::new();
    input.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err(usage("Standard input is larger than 10 MB. Nothing was sent").into());
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| usage("Standard input is not UTF-8 text. Nothing was sent"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let empty = text.trim().is_empty();
    match given {
        Some(text) if empty => Ok(Prompt { text, piped: false }),
        Some(prompt) => Ok(Prompt {
            text: format!("{prompt}\n\n<stdin>\n{}\n</stdin>", text.trim_end()),
            piped: true,
        }),
        None if empty => Err(usage("The prompt is empty").into()),
        None => Ok(Prompt {
            text: text.trim_end().into(),
            piped: true,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn piped_text_is_the_prompt_or_follows_it() -> Result<(), Box<dyn Error>> {
        let read = |given: Option<&str>, input: &str| {
            combine(given.map(Into::into), input.as_bytes()).map(|p| (p.text, p.piped))
        };
        assert_eq!(read(None, "\u{feff}Fix it\r\n")?, ("Fix it".into(), true));
        assert_eq!(read(Some("Fix it"), " \n")?, ("Fix it".into(), false));
        assert_eq!(
            read(Some("Summarize"), "a\n  b\n\n")?,
            ("Summarize\n\n<stdin>\na\n  b\n</stdin>".into(), true)
        );
        assert!(read(None, "\n").is_err());
        Ok(())
    }

    #[test]
    fn large_or_binary_input_is_refused_as_a_whole() -> Result<(), Box<dyn Error>> {
        let refused = |input: &mut dyn Read| -> Result<String, Box<dyn Error>> {
            match combine(Some("Summarize".into()), input) {
                Err(error) => Ok(error.downcast::<clap::Error>()?.to_string()),
                Ok(_) => Err("the input was accepted".into()),
            }
        };
        let limit = LIMIT as u64;
        assert!(refused(&mut io::repeat(b'a').take(limit + 1))?.contains("10 MB"));
        assert!(refused(&mut &b"\xff\xfe"[..])?.contains("UTF-8"));
        assert_eq!(
            combine(None, io::repeat(b'a').take(limit))?.text.len(),
            LIMIT
        );
        Ok(())
    }
}
