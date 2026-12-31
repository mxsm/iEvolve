//! Reports what works on this computer. It sends nothing and changes nothing.

use ievolve_runtime::{CloudAccess, Level, Settings};
use std::{
    error::Error,
    io::{self, IsTerminal, Write},
    path::Path,
};

/// One line of the report, with a suggested fix for a problem.
#[derive(Debug, PartialEq)]
struct Finding {
    ok: bool,
    text: String,
    fix: Option<&'static str>,
}

fn good(text: impl Into<String>) -> Finding {
    Finding {
        ok: true,
        text: text.into(),
        fix: None,
    }
}

fn bad(text: impl Into<String>, fix: &'static str) -> Finding {
    Finding {
        ok: false,
        text: text.into(),
        fix: Some(fix),
    }
}

pub(super) fn run(project: &Path) -> Result<(), Box<dyn Error>> {
    let client = CloudAccess::system()?;
    let mut problems = 0;
    let mut show = |name: &str, finding: Finding| -> io::Result<()> {
        problems += usize::from(!finding.ok);
        let mut out = io::stdout().lock();
        let mark = if finding.ok { "ok " } else { "fix" };
        writeln!(out, "{mark}  {name:<15} {}", finding.text)?;
        if let Some(fix) = finding.fix {
            writeln!(out, "{:21}{fix}", "")?;
        }
        out.flush()
    };
    let size = ievolve_tui::terminal_size().ok();
    show(
        "Terminal",
        terminal(
            io::stdin().is_terminal() && io::stdout().is_terminal(),
            size,
        ),
    )?;
    show("OpenAI key", key(client.has_key().ok()))?;
    show("Project access", access(client.egress(project).ok()))?;
    match problems {
        0 => Ok(()),
        1 => Err("Found 1 problem.".into()),
        n => Err(format!("Found {n} problems.").into()),
    }
}

fn terminal(attached: bool, size: Option<(u16, u16)>) -> Finding {
    match size {
        _ if !attached => good("Not a terminal. ievolve exec works here, the interface does not"),
        Some((width, height)) if width < 40 || height < 12 => bad(
            format!("Only {width} by {height} characters"),
            "Make the window larger, at least 40 by 12.",
        ),
        Some((width, height)) => good(format!("{width} by {height} characters")),
        None => good("Size unknown"),
    }
}

fn key(saved: Option<bool>) -> Finding {
    match saved {
        Some(true) => good("Saved in the system credential store. Not checked with OpenAI"),
        Some(false) => bad(
            "Not saved",
            "Run ievolve login, or use a local model with --model qwen3:1.7b.",
        ),
        None => bad(
            "The system credential store does not answer",
            "Unlock or start it. iEvolve also keeps the session keys there.",
        ),
    }
}

fn access(settings: Option<Settings>) -> Finding {
    match settings {
        Some(settings) if settings.openai => good("This project may use OpenAI"),
        Some(settings) if settings.level == Level::Unrestricted => {
            good("This project asks before it first uses OpenAI")
        }
        Some(_) => bad(
            "This project may not use OpenAI",
            "Run ievolve egress allow openai here. A local model needs no permission.",
        ),
        None => bad(
            "The permissions of this project cannot be read",
            "Check that IEVOLVE_HOME and the project are ordinary local folders.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_problem_suggests_a_fix() {
        for finding in [
            terminal(true, Some((80, 24))),
            terminal(false, None),
            key(Some(true)),
            access(Some(Settings {
                openai: true,
                ..Settings::default()
            })),
        ] {
            assert!(finding.ok && finding.fix.is_none(), "{finding:?}");
        }
        for finding in [
            terminal(true, Some((30, 24))),
            key(Some(false)),
            key(None),
            access(Some(Settings::default())),
            access(None),
        ] {
            assert!(!finding.ok && finding.fix.is_some(), "{finding:?}");
        }
    }
}
