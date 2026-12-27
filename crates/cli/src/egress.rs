use ievolve_runtime::{CloudAccess, Level, OPENAI_NOTICE, Settings, domain};
use std::{
    env,
    error::Error,
    ffi::OsString,
    io::{self, IsTerminal, Write},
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

fn selected(names: &[&str]) -> Result<Settings> {
    if names.is_empty() {
        return Err(super::USAGE.into());
    }
    let mut settings = Settings {
        level: Level::Selected,
        ..Default::default()
    };
    for name in names {
        if *name == "openai" {
            settings.openai = true;
        } else if *name == "search" {
            settings.search = true;
        } else {
            settings.domains.insert(domain(name).ok_or(
                "Use an exact public domain name without a scheme, port, wildcard or path.",
            )?);
        }
    }
    if settings.search && !settings.openai {
        return Err("Add openai to authorize hosted search.".into());
    }
    settings.fetch = !settings.domains.is_empty();
    Ok(settings)
}

fn disclosure(settings: &Settings) -> String {
    let mut notice = String::from("Replace this project's existing permissions. ");
    if settings.openai {
        notice.push_str(OPENAI_NOTICE);
    }
    if settings.search || settings.level == Level::Unrestricted {
        notice.push_str("\nIf OpenAI is allowed, it can search the public web for individually approved queries. This can disclose project data beyond approved domains. Source paths are logged locally.");
    }
    if settings.level == Level::Unrestricted {
        notice.push_str("Unrestricted mode can request any public domain or supported provider. Each new destination requires approval before its first connection. This covers commands, page requests and remote MCP servers. OpenAI may receive conversations, file contents, project instructions and command output after approval.");
    }
    if settings.level == Level::Unrestricted || !settings.domains.is_empty() {
        notice.push_str("\nAn approved web fetch or command can send an HTTPS GET path and query containing project data through the download proxy. The recipient controls retention. Web fetch paths are logged locally without query strings.");
        if !settings.domains.is_empty() {
            notice.push_str(&format!("\nApproved destinations {:?}", settings.domains));
        }
    }
    notice
}

pub(super) fn run(args: &[OsString]) -> Result {
    let args = args
        .iter()
        .map(|a| a.to_str().ok_or(super::USAGE))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let project = env::current_dir()?.canonicalize()?;
    let display = project.to_string_lossy();
    let label = display
        .strip_prefix(r"\\?\")
        .unwrap_or(&display)
        .chars()
        .flat_map(|c| c.escape_debug())
        .collect::<String>()
        .replace("\\\\", "\\");
    let access = CloudAccess::system()?;
    match args.as_slice() {
        ["status"] => println!("{}", serde_json::to_string(&access.egress(&project)?)?),
        ["log"] => {
            for entry in access.connections(&project)? {
                println!("{}", serde_json::to_string(&entry)?);
            }
        }
        ["allow", "openai"] | ["revoke", "openai"] => {
            let allow = args[0] == "allow";
            if allow {
                confirm(
                    &format!("Project {label}\n{OPENAI_NOTICE}"),
                    "the current project",
                )?;
            }
            access.set(&project, allow)?;
            println!(
                "OpenAI access {} for {label}.",
                if allow { "allowed" } else { "revoked" }
            );
        }
        ["local"] => {
            access.configure_egress(&project, &Settings::default())?;
            println!("Local only for {label}.");
        }
        ["selected", ..] | ["unrestricted"] => {
            let settings = if args[0] == "selected" {
                selected(&args[1..])?
            } else {
                Settings {
                    level: Level::Unrestricted,
                    ..Default::default()
                }
            };
            confirm(
                &format!("Project {label}\n{}", disclosure(&settings)),
                "the current project",
            )?;
            access.configure_egress(&project, &settings)?;
            println!("Egress permissions saved for {label}.");
        }
        _ => return Err(super::USAGE.into()),
    }
    if matches!(args.as_slice(), ["allow", "openai"] | ["selected", ..]) {
        let pending = access.older_memories(&project)?;
        if pending > 0 {
            let yes = ask(
                &format!(
                    "Also share older project memory with OpenAI ({pending} eligible)? Declining keeps them local. Entries marked local-only stay local."
                ),
                "older memory",
            )?;
            access.decide_older(&project, yes)?;
        }
    }
    Ok(())
}
