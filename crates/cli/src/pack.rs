use ievolve_runtime::CloudAccess;
use std::{env, error::Error, ffi::OsString, path::Path};

const USAGE: &str =
    "Usage: ievolve pack check <folder> | add <folder> | list | show <id> [version]";

#[derive(Debug, PartialEq)]
enum Command<'a> {
    Add(&'a Path),
    List,
    Show(&'a str, Option<u32>),
}

fn parse(args: &[OsString]) -> Result<Command<'_>, &'static str> {
    match args {
        [cmd, folder] if cmd == "add" && !folder.is_empty() => {
            if folder.as_encoded_bytes().starts_with(b"--") {
                return Err(USAGE);
            }
            Ok(Command::Add(Path::new(folder)))
        }
        [cmd] if cmd == "list" => Ok(Command::List),
        [cmd, id, rest @ ..] if cmd == "show" => {
            let id = id
                .to_str()
                .filter(|s| !s.is_empty() && !s.starts_with("--"))
                .ok_or(USAGE)?;
            let version = match rest {
                [] => None,
                [arg] => Some(
                    arg.to_str()
                        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
                        .and_then(|s| s.parse::<u32>().ok())
                        .filter(|n| *n > 0)
                        .ok_or("Pack version must be a positive integer.")?,
                ),
                _ => return Err(USAGE),
            };
            Ok(Command::Show(id, version))
        }
        _ => Err(USAGE),
    }
}

pub(super) fn output(args: &[OsString]) -> Result<String, Box<dyn Error>> {
    if let [cmd, folder] = args
        && cmd == "check"
    {
        let pack = ievolve_runtime::pack::check_pack(Path::new(folder))?;
        return Ok(format!(
            "{} v{} passed static checks (cases={}, unapproved commands={}). Nothing ran. Benefit unproven.",
            pack.id(),
            pack.version(),
            pack.cases().len(),
            pack.check_count()
        ));
    }
    let command = parse(args)?;
    let project = env::current_dir()?.canonicalize()?;
    let access = CloudAccess::system()?;
    let json = match command {
        Command::Add(folder) => serde_json::to_string(&access.add_pack(&project, folder)?),
        Command::List => serde_json::to_string(&access.pack_versions(&project)?),
        Command::Show(id, version) => {
            serde_json::to_string(&access.show_pack(&project, id, version)?)
        }
    };
    Ok(json?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_drafts_and_selects_latest_or_exact_versions() -> Result<(), &'static str> {
        let add = ["add", "my pack"].map(OsString::from);
        assert_eq!(parse(&add)?, Command::Add(Path::new("my pack")));
        assert_eq!(parse(&["list".into()])?, Command::List);
        let show = ["show", "compat", "4294967295"].map(OsString::from);
        assert_eq!(parse(&show[..2])?, Command::Show("compat", None));
        assert_eq!(parse(&show)?, Command::Show("compat", Some(u32::MAX)));
        Ok(())
    }

    #[test]
    fn rejects_missing_arguments_and_approval_requests() {
        for args in [
            &[][..],
            &["add"],
            &["add", ""],
            &["show"],
            &["show", ""],
            &["show", "compat", "1", "2"],
            &["list", "compat"],
            &["approve", "compat"],
            &["confirm", "compat"],
            &["add", "folder", "--approve"],
            &["add", "--approve"],
            &["show", "compat", "--approve"],
        ] {
            let words = args.iter().map(|&s| OsString::from(s)).collect::<Vec<_>>();
            assert!(parse(&words).is_err(), "{args:?}");
        }
    }

    #[test]
    fn an_invalid_version_never_falls_back_to_latest() {
        for value in ["", "0", "-1", "+1", "1.0", "v1", " 1", "4294967296"] {
            let args = ["show", "compat", value].map(OsString::from);
            assert!(parse(&args).is_err(), "{value:?}");
        }
    }

    #[test]
    fn check_reports_unproven_benefit_without_printing_commands() -> Result<(), Box<dyn Error>> {
        let sample = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/packs/external-message-compat");
        let line = output(&["check".into(), sample.into_os_string()])?;
        assert!(line.contains("external-message-compat v1"));
        assert!(line.contains("unapproved commands=1"));
        assert!(line.contains("Nothing ran."));
        assert!(line.contains("Benefit unproven."));
        assert!(!line.contains("python"));
        Ok(())
    }
}
