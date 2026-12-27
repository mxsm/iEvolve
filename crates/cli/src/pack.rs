use ievolve_runtime::CloudAccess;
use std::{env, error::Error, ffi::OsString, path::Path};

const USAGE: &str = "Usage: ievolve pack check <folder> | add <folder> | list | show <id> [version]
       ievolve pack approve <id> [version]
       ievolve pack confirm <id> [version]
Approve starts a trial for a behavior-verified version (latest by default).
Confirm activates the trial version after it triggers on three distinct tasks.
Both require an interactive terminal and separate decisions for each check and the pack.";

#[derive(Debug, PartialEq)]
enum Command<'a> {
    Add(&'a Path),
    List,
    Show(&'a str, Option<u32>),
    Approve(&'a str, Option<u32>),
    Confirm(&'a str, Option<u32>),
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
        [cmd, id, rest @ ..] if cmd == "show" || cmd == "approve" || cmd == "confirm" => {
            let id = id
                .to_str()
                .filter(|s| !s.is_empty() && !s.starts_with(if cmd == "show" { "--" } else { "-" }))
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
            Ok(if cmd == "approve" {
                Command::Approve(id, version)
            } else if cmd == "confirm" {
                Command::Confirm(id, version)
            } else {
                Command::Show(id, version)
            })
        }
        _ => Err(USAGE),
    }
}

// serde_json already quotes shell-independent JSON syntax and C0 controls.
// Escape invisible Unicode in the returned title without changing its value.
fn terminal_json(text: String) -> String {
    let mut safe = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() || (!ch.is_ascii() && ch.escape_debug().count() > 1) {
            for unit in ch.encode_utf16(&mut [0; 2]) {
                safe.push_str(&format!("\\u{unit:04x}"));
            }
        } else {
            safe.push(ch);
        }
    }
    safe
}

pub(super) fn output(args: &[OsString]) -> Result<String, Box<dyn Error>> {
    if matches!(args, [arg] if arg == "--help") {
        return Ok(USAGE.to_owned());
    }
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
    if matches!(command, Command::Approve(..) | Command::Confirm(..))
        && super::interactive::user().is_none()
    {
        return Err("An interactive terminal is required for pack approval.".into());
    }
    let project = env::current_dir()?.canonicalize()?;
    let access = CloudAccess::system()?;
    let json = match command {
        Command::Add(folder) => serde_json::to_string(&access.add_pack(&project, folder)?),
        Command::List => serde_json::to_string(&access.pack_versions(&project)?),
        Command::Show(id, version) => {
            serde_json::to_string(&access.show_pack(&project, id, version)?)
        }
        Command::Approve(id, version) => {
            serde_json::to_string(&access.approve_pack(&project, id, version)?).map(terminal_json)
        }
        Command::Confirm(id, version) => {
            serde_json::to_string(&access.confirm_pack(&project, id, version)?).map(terminal_json)
        }
    };
    Ok(json?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_json_preserves_the_title_and_escapes_terminal_controls() -> serde_json::Result<()> {
        let raw = "A\u{202e}\u{2066}\u{7f}\x1b[2J 文档";
        let json = terminal_json(serde_json::to_string(raw)?);
        assert!(!json.contains(['\u{202e}', '\u{2066}', '\u{7f}', '\x1b']));
        assert_eq!(serde_json::from_str::<String>(&json)?, raw);
        Ok(())
    }

    #[test]
    fn accepts_drafts_and_selects_latest_or_exact_versions() -> Result<(), &'static str> {
        let add = ["add", "my pack"].map(OsString::from);
        assert_eq!(parse(&add)?, Command::Add(Path::new("my pack")));
        assert_eq!(parse(&["list".into()])?, Command::List);
        let show = ["show", "compat", "4294967295"].map(OsString::from);
        assert_eq!(parse(&show[..2])?, Command::Show("compat", None));
        assert_eq!(parse(&show)?, Command::Show("compat", Some(u32::MAX)));
        let approve = ["approve", "compat", "8"].map(OsString::from);
        assert_eq!(parse(&approve[..2])?, Command::Approve("compat", None));
        assert_eq!(parse(&approve)?, Command::Approve("compat", Some(8)));
        let confirm = ["confirm", "compat", "4"].map(OsString::from);
        assert_eq!(parse(&confirm[..2])?, Command::Confirm("compat", None));
        assert_eq!(parse(&confirm)?, Command::Confirm("compat", Some(4)));
        Ok(())
    }

    #[test]
    fn rejects_missing_arguments_and_approval_flags() {
        for args in [
            &[][..],
            &["add"],
            &["add", ""],
            &["show"],
            &["show", ""],
            &["show", "compat", "1", "2"],
            &["list", "compat"],
            &["approve"],
            &["approve", ""],
            &["approve", "--yes"],
            &["approve", "-y"],
            &["approve", "compat", "--yes"],
            &["approve", "compat", "1", "--yes"],
            &["confirm"],
            &["confirm", ""],
            &["confirm", "--yes"],
            &["confirm", "-y"],
            &["confirm", "compat", "--yes"],
            &["confirm", "compat", "2", "yes"],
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
            for action in ["show", "approve", "confirm"] {
                let args = [action, "compat", value].map(OsString::from);
                assert!(parse(&args).is_err(), "{action} {value:?}");
            }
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
