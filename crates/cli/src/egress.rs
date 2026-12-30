use crate::{
    args::{Egress, usage},
    confirm::{ask, confirm, confirm_typed},
};
use ievolve_runtime::{CloudAccess, Level, NativeProvider, Settings, domain};
use std::{error::Error, path::Path};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

fn selected(names: &[String]) -> Result<Settings> {
    let mut settings = Settings {
        level: Level::Selected,
        ..Default::default()
    };
    for name in names {
        if name == "openai" {
            settings.openai = true;
        } else if name == "deepseek" {
            settings.deepseek = true;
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
        Egress::Allow(target) | Egress::Revoke(target) => {
            let provider = NativeProvider::ALL
                .into_iter()
                .find(|p| p.id() == target.name)
                .ok_or_else(|| usage("Unknown native provider."))?;
            let allow = matches!(command, Egress::Allow(_));
            if allow {
                confirm(
                    &format!("Project {label}\n{}", provider.notice()),
                    "the current project",
                )?;
            }
            access.set_provider(project, provider, allow)?;
            println!(
                "{} access {} for {label}.",
                match provider {
                    NativeProvider::OpenAi => "OpenAI",
                    NativeProvider::DeepSeek => "DeepSeek",
                },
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
            let confirm = match settings.level {
                Level::Unrestricted => confirm_typed,
                _ => confirm,
            };
            confirm(
                &format!("Project {label}\n{}", disclosure(&settings)),
                "the current project",
            )?;
            access.configure_egress(project, &settings)?;
            println!("Egress permissions saved for {label}.");
        }
    }
    if matches!(command, Egress::Allow(p) if p.name == "openai")
        || matches!(command, Egress::Selected { names } if names.iter().any(|n| n == "openai"))
    {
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
