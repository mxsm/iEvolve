use ievolve_runtime::CloudAccess;
use std::{env, ffi::OsString};

const USAGE: &str = "Usage: ievolve eval list | show <id> | remove <id>";
const UNAVAILABLE: &str = "Cannot open the project's evaluation catalog.";

#[derive(Debug, PartialEq)]
enum Command {
    List,
    Show(i64),
    Remove(i64),
}

fn parse(args: &[OsString]) -> Result<Command, &'static str> {
    match args {
        [cmd] if cmd == "list" => Ok(Command::List),
        [cmd, id] if cmd == "show" || cmd == "remove" => {
            let id = id
                .to_str()
                .filter(|text| text.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|text| text.parse::<i64>().ok())
                .filter(|n| *n > 0)
                .ok_or(USAGE)?;
            if cmd == "show" {
                Ok(Command::Show(id))
            } else {
                Ok(Command::Remove(id))
            }
        }
        _ => Err(USAGE),
    }
}

pub(super) fn output(args: &[OsString]) -> Result<String, &'static str> {
    let command = parse(args)?;
    let project = env::current_dir()
        .and_then(|dir| dir.canonicalize())
        .map_err(|_| UNAVAILABLE)?;
    let access = CloudAccess::system().map_err(|_| UNAVAILABLE)?;
    let json = match command {
        Command::List => {
            serde_json::to_string(&access.evaluations(&project).map_err(|_| UNAVAILABLE)?)
        }
        Command::Show(id) => {
            let details = access
                .show_evaluation(&project, id)
                .map_err(|_| "Cannot read this evaluation in the current project.")?;
            serde_json::to_string(&details)
        }
        Command::Remove(id) => {
            access
                .remove_evaluation(&project, id)
                .map_err(|_| "Cannot remove this evaluation in the current project.")?;
            serde_json::to_string(&serde_json::json!({ "removed": id }))
        }
    };
    json.map_err(|_| "Cannot display evaluation metadata.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_listing_and_a_single_positive_task_number() -> Result<(), &'static str> {
        assert_eq!(parse(&["list".into()])?, Command::List);
        assert_eq!(parse(&["show".into(), "1".into()])?, Command::Show(1));
        assert_eq!(
            parse(&["remove".into(), i64::MAX.to_string().into()])?,
            Command::Remove(i64::MAX)
        );
        Ok(())
    }

    #[test]
    fn rejects_unknown_actions_and_extra_arguments_without_echoing_input() {
        for args in [
            &[][..],
            &["add", "private/path"],
            &["list", "--holdout"],
            &["show"],
            &["remove"],
            &["show", "1", "--raw"],
            &["remove", "1", "2"],
            &["run", "1"],
        ] {
            let args = args.iter().map(OsString::from).collect::<Vec<_>>();
            assert_eq!(parse(&args), Err(USAGE));
        }
    }

    #[test]
    fn only_ascii_decimal_ids_are_valid() {
        for cmd in ["show", "remove"] {
            for id in [
                "",
                "0",
                "-1",
                "+1",
                "--all",
                " 1",
                "1.0",
                "１",
                "1\n",
                "1;ls",
                "9223372036854775808",
            ] {
                assert_eq!(parse(&[cmd.into(), id.into()]), Err(USAGE));
            }
        }
    }
}
