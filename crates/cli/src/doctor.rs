//! Reports what works on this computer. It sends nothing and changes nothing.

use ievolve_runtime::{Assessment, CloudAccess, Fault, Level, Settings, assess};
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
    // The live sandbox probes can take several seconds.
    show("Sandbox", sandbox(assess()))?;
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

/// What is wrong with the sandbox, and how to repair it.
pub(super) fn explain(fault: Fault) -> (String, &'static str) {
    let finding = sandbox(Err(fault));
    (finding.text, finding.fix.unwrap_or_default())
}

pub(super) fn check_sandbox() -> Result<(), String> {
    let result = sandbox(assess());
    if result.ok {
        Ok(())
    } else {
        Err(format!(
            "{}. {}",
            result.text,
            result.fix.unwrap_or_default()
        ))
    }
}

fn sandbox(result: Result<Assessment, Fault>) -> Finding {
    match result {
        Ok(result) if result.passed() => {
            good("Blocks the desktop, private keys and the network. Project edits work")
        }
        Ok(result) => {
            let failed: Vec<_> = [
                (result.desktop_blocked, "the desktop"),
                (result.ssh_blocked, "private keys"),
                (result.network_blocked, "the network"),
                (result.edit_allowed, "project edits"),
            ]
            .into_iter()
            .filter_map(|(ok, name)| (!ok).then_some(name))
            .collect();
            bad(
                format!("Wrong result for {}", failed.join(", ")),
                "Do not run commands until ievolve sandbox check passes.",
            )
        }
        Err(Fault::Windows) => bad(
            "Windows process containers are unavailable",
            "Update Windows 11 and check whether security policy permits MXC process containers.",
        ),
        Err(Fault::Unsupported) => bad(
            "Command isolation is unavailable on this platform",
            "Run sandboxed commands on Windows 11 or Linux.",
        ),
        Err(Fault::Python) => bad(
            "Python 3 is missing",
            "Install the python3 package on Linux.",
        ),
        Err(Fault::Bubblewrap) => bad(
            "Bubblewrap is missing",
            "Install the bubblewrap package on Linux.",
        ),
        Err(Fault::Inconclusive) => bad(
            "The test gave no clear result",
            if cfg!(windows) {
                "Check Windows PowerShell, your local NTFS profile and IPv4 and IPv6 loopback. Keep commands disabled until the check passes."
            } else {
                "Check Bubblewrap and unprivileged user namespaces before running commands."
            },
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_problem_suggests_a_fix() {
        let mut passed = Assessment {
            desktop_blocked: true,
            ssh_blocked: true,
            network_blocked: true,
            edit_allowed: true,
        };
        for finding in [
            terminal(true, Some((80, 24))),
            terminal(false, None),
            key(Some(true)),
            access(Some(Settings {
                openai: true,
                ..Settings::default()
            })),
            sandbox(Ok(passed)),
        ] {
            assert!(finding.ok && finding.fix.is_none(), "{finding:?}");
        }
        passed.network_blocked = false;
        for finding in [
            terminal(true, Some((30, 24))),
            key(Some(false)),
            key(None),
            access(Some(Settings::default())),
            access(None),
            sandbox(Ok(passed)),
            sandbox(Err(Fault::Windows)),
            sandbox(Err(Fault::Unsupported)),
            sandbox(Err(Fault::Python)),
            sandbox(Err(Fault::Bubblewrap)),
            sandbox(Err(Fault::Inconclusive)),
        ] {
            assert!(!finding.ok && finding.fix.is_some(), "{finding:?}");
        }
        assert_eq!(sandbox(Ok(passed)).text, "Wrong result for the network");
    }
}
