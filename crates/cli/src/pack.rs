use ievolve_runtime::CloudAccess;
use std::{
    env,
    error::Error,
    ffi::{OsStr, OsString},
    path::Path,
};

const USAGE: &str = "Usage: ievolve pack check <folder> | add <folder> | list | show <id> [version]
       ievolve pack approve <id> [version]
       ievolve pack confirm <id> [version]
       ievolve pack reject <id> <version> <reason>
       ievolve pack disable <id>
       ievolve pack rollback <id>
       ievolve pack history <id>
Approve starts a trial for a behavior-verified version (latest by default).
Confirm activates the trial version after it triggers on three distinct tasks.
Both require an interactive terminal and separate decisions for each check and the pack.
Reject an unapproved draft or practiced version. Quote a multiword reason (up to 500 characters).
For a queue proposal, rejection covers all its draft and practiced versions.
Disable suspends the selected version. Rollback restores the previous valid user
approval or clears the selection if none remains. Both need a current selection.
History lists project decisions. List and show compare the latest evaluation
model with the default model without starting another evaluation.";

#[derive(Debug, PartialEq)]
enum Command<'a> {
    Add(&'a Path),
    List,
    Show(&'a str, Option<u32>),
    Approve(&'a str, Option<u32>),
    Confirm(&'a str, Option<u32>),
    Reject(&'a str, u32, &'a str),
    Disable(&'a str),
    Rollback(&'a str),
    History(&'a str),
}

fn version(value: &OsStr) -> Result<u32, &'static str> {
    value
        .to_str()
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|n| *n > 0)
        .ok_or("Pack version must be a positive integer.")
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
        [cmd, id, rest @ ..] => {
            let id = id
                .to_str()
                .filter(|s| {
                    !s.trim().is_empty() && !s.starts_with(if cmd == "show" { "--" } else { "-" })
                })
                .ok_or(USAGE)?;
            match (cmd.to_str().ok_or(USAGE)?, rest) {
                ("show", []) => Ok(Command::Show(id, None)),
                ("show", [n]) => Ok(Command::Show(id, Some(version(n)?))),
                ("approve", []) => Ok(Command::Approve(id, None)),
                ("approve", [n]) => Ok(Command::Approve(id, Some(version(n)?))),
                ("confirm", []) => Ok(Command::Confirm(id, None)),
                ("confirm", [n]) => Ok(Command::Confirm(id, Some(version(n)?))),
                ("reject", [n, reason]) => {
                    let reason = reason
                        .to_str()
                        .filter(|s| {
                            !s.trim().is_empty()
                                && !s.starts_with('-')
                                && !s.contains(char::is_control)
                        })
                        .ok_or(USAGE)?;
                    Ok(Command::Reject(id, version(n)?, reason))
                }
                ("disable", []) => Ok(Command::Disable(id)),
                ("rollback", []) => Ok(Command::Rollback(id)),
                ("history", []) => Ok(Command::History(id)),
                _ => Err(USAGE),
            }
        }
        _ => Err(USAGE),
    }
}

// serde_json already quotes shell-independent JSON syntax and C0 controls.
// Escape invisible Unicode in titles and reasons without changing their values.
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
        Command::List => serde_json::to_string(&access.inspect_packs(&project)?).map(terminal_json),
        Command::Show(id, version) => {
            serde_json::to_string(&access.inspect_pack(&project, id, version)?).map(terminal_json)
        }
        Command::Approve(id, version) => {
            serde_json::to_string(&access.approve_pack(&project, id, version)?).map(terminal_json)
        }
        Command::Confirm(id, version) => {
            serde_json::to_string(&access.confirm_pack(&project, id, version)?).map(terminal_json)
        }
        Command::Reject(id, version, reason) => {
            serde_json::to_string(&access.reject_pack_version(&project, id, version, reason)?)
                .map(terminal_json)
        }
        Command::Disable(id) => {
            serde_json::to_string(&access.disable_pack(&project, id)?).map(terminal_json)
        }
        Command::Rollback(id) => {
            serde_json::to_string(&access.rollback_pack(&project, id)?).map(terminal_json)
        }
        Command::History(id) => {
            serde_json::to_string(&access.pack_decisions(&project, id)?).map(terminal_json)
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
    fn only_rejection_takes_a_version_and_reason() -> Result<(), &'static str> {
        let reject = ["reject", "compat", "2", "Wrong file scope"].map(OsString::from);
        assert_eq!(
            parse(&reject)?,
            Command::Reject("compat", 2, "Wrong file scope")
        );
        for (action, command) in [
            ("disable", Command::Disable("compat")),
            ("rollback", Command::Rollback("compat")),
            ("history", Command::History("compat")),
        ] {
            let args = [action, "compat"].map(OsString::from);
            assert_eq!(parse(&args)?, command);
        }
        Ok(())
    }

    #[test]
    fn decisions_require_explicit_arguments_and_cannot_choose_a_rollback_target() {
        for args in [
            &["reject"][..],
            &["reject", "compat"],
            &["reject", "compat", "1"],
            &["reject", "", "1", "wrong scope"],
            &["reject", "--all", "1", "wrong scope"],
            &["reject", "compat", "1", "  "],
            &["reject", "compat", "1", "--yes"],
            &["reject", "compat", "1", "two\nlines"],
            &["reject", "compat", "1", "wrong", "scope"],
        ] {
            let words = args.iter().map(|&s| OsString::from(s)).collect::<Vec<_>>();
            assert!(parse(&words).is_err(), "{args:?}");
        }
        for action in ["disable", "rollback", "history"] {
            assert!(parse(&[action.into()]).is_err());
            assert!(parse(&[action.into(), "".into()]).is_err());
            assert!(parse(&[action.into(), "--all".into()]).is_err());
            assert!(parse(&[action.into(), "compat".into(), "2".into()]).is_err());
        }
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
            let reject = ["reject", "compat", value, "wrong scope"].map(OsString::from);
            assert!(parse(&reject).is_err(), "reject {value:?}");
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
