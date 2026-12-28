use crate::args::{Egress, usage};
use ievolve_runtime::{CloudAccess, Level, OPENAI_NOTICE, Settings, domain};
use std::{
    error::Error,
    io::{self, IsTerminal, Write},
    path::Path,
};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

/// Show what the user is about to allow and require a typed yes.
pub(super) fn confirm(notice: &str, scope: &str) -> Result {
    if ask(notice, scope)? {
        Ok(())
    } else {
        Err("Permission unchanged.".into())
    }
}
/// Ask a question where no is an ordinary answer.
pub(super) fn ask(notice: &str, scope: &str) -> Result<bool> {
    eprintln!("{notice}");
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err("An interactive terminal is required to grant permission.".into());
    }
    eprint!("Allow this for {scope}? Type yes to confirm [no] ");
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(answer.trim_end_matches(['\r', '\n']) == "yes")
}

fn selected(names: &[String]) -> Result<Settings> {
    let mut settings = Settings {
        level: Level::Selected,
        ..Default::default()
    };
    for name in names {
        if name == "openai" {
            settings.openai = true;
        } else if name == "search" {
            settings.search = true;
        } else {
            settings.domains.insert(domain(name).ok_or_else(|| {
                usage(format!(
                    "Cannot use {name:?}. Use an exact public domain name without a scheme, port, wildcard or path."
                ))
            })?);
        }
    }
    if settings.search && !settings.openai {
        return Err(usage("Add openai to authorize hosted search.").into());
    }
    settings.fetch = !settings.domains.is_empty();
    Ok(settings)
}

use ievolve_runtime::egress_disclosure as disclosure;

pub(super) fn run(project: &Path, command: &Egress) -> Result {
    let display = project.to_string_lossy();
    let label = display
        .strip_prefix(r"\\?\")
        .unwrap_or(&display)
        .chars()
        .flat_map(|c| c.escape_debug())
        .collect::<String>()
        .replace("\\\\", "\\");
    let access = CloudAccess::system()?;
    match command {
        Egress::Status => println!("{}", serde_json::to_string(&access.egress(project)?)?),
        Egress::Log => {
            for entry in access.connections(project)? {
                println!("{}", serde_json::to_string(&entry)?);
            }
        }
        Egress::Allow(_) | Egress::Revoke(_) => {
            let allow = matches!(command, Egress::Allow(_));
            if allow {
                confirm(
                    &format!("Project {label}\n{OPENAI_NOTICE}"),
                    "the current project",
                )?;
            }
            access.set(project, allow)?;
            println!(
                "OpenAI access {} for {label}.",
                if allow { "allowed" } else { "revoked" }
            );
        }
        Egress::Local => {
            access.configure_egress(project, &Settings::default())?;
            println!("Local only for {label}.");
        }
        Egress::Selected { .. } | Egress::Unrestricted => {
            let settings = match command {
                Egress::Selected { names } => selected(names)?,
                _ => Settings {
                    level: Level::Unrestricted,
                    ..Default::default()
                },
            };
            confirm(
                &format!("Project {label}\n{}", disclosure(&settings)),
                "the current project",
            )?;
            access.configure_egress(project, &settings)?;
            println!("Egress permissions saved for {label}.");
        }
    }
    if matches!(command, Egress::Allow(_) | Egress::Selected { .. }) {
        let pending = access.older_memories(project)?;
        if pending > 0 {
            let yes = ask(
                &format!(
                    "Also share older project memory with OpenAI ({pending} eligible)? Declining keeps them local. Entries marked local-only stay local."
                ),
                "older memory",
            )?;
            access.decide_older(project, yes)?;
        }
    }
    Ok(())
}
