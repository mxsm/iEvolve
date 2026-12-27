use ievolve_runtime::{
    CloudAccess,
    eval::{Class, Import, RunRequest, Split},
};
use std::{env, ffi::OsString, path::Path};

mod report;
mod run;

const USAGE: &str = "Usage: ievolve eval list | show <id> | remove <id>
       ievolve eval run <pack> [--arms B,D|A,B,C,D] [--model NAME] [--effort EFFORT] [--max-usd AMOUNT]
       ievolve eval run <pack> --resume <run-id|latest>
       The comparison budget defaults to USD 1. Use a positive amount up to USD 1000 with at most six decimal places.
       ievolve eval report <pack> [--run <positive-id>] [--json]
       ievolve eval add <practice|holdout> <positive|negative|regression> <source>
       folder <directory>
       commit <id> --goal <text> --command <command> [--hide <test> ...]
       task <session> <message> [--requirement <name>] [--hide <test> ...]";
const UNAVAILABLE: &str = "Cannot open the project's evaluation catalog.";

#[derive(Debug, PartialEq)]
enum Command<'a> {
    Add(Addition<'a>),
    List,
    Show(i64),
    Remove(i64),
    Run(&'a str, RunRequest),
    Report {
        pack: &'a str,
        run: Option<i64>,
        json: bool,
    },
}

#[derive(Debug, PartialEq)]
struct Addition<'a> {
    split: Split,
    class: Class,
    source: Source<'a>,
    hidden: Vec<String>,
}

#[derive(Debug, PartialEq)]
enum Source<'a> {
    Folder(&'a Path),
    Commit {
        commit: &'a str,
        goal: &'a str,
        command: &'a str,
    },
    Task {
        session: &'a str,
        message: usize,
        requirement: Option<&'a str>,
    },
}

fn value(arg: &OsString) -> Result<&str, &'static str> {
    arg.to_str()
        .filter(|s| !s.trim().is_empty() && !s.starts_with("--"))
        .ok_or(USAGE)
}

fn number(arg: &OsString) -> Result<i64, &'static str> {
    arg.to_str()
        .filter(|text| text.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|text| text.parse::<i64>().ok())
        .filter(|n| *n > 0)
        .ok_or(USAGE)
}

impl<'a> Addition<'a> {
    fn parse(args: &'a [OsString]) -> Result<Self, &'static str> {
        let [split, class, rest @ ..] = args else {
            return Err(USAGE);
        };
        let split = match value(split)? {
            "practice" => Split::Practice,
            "holdout" => Split::Holdout,
            _ => return Err(USAGE),
        };
        let class = match value(class)? {
            "positive" => Class::Positive,
            "negative" => Class::Negative,
            "regression" => Class::Regression,
            _ => return Err(USAGE),
        };
        let (source, mut flags) = match rest {
            [kind, dir] if kind == "folder" => {
                value(dir)?;
                return Ok(Self {
                    source: Source::Folder(Path::new(dir)),
                    hidden: vec![],
                    split,
                    class,
                });
            }
            [kind, commit, g, goal, c, command, rest @ ..]
                if kind == "commit" && g == "--goal" && c == "--command" =>
            {
                (
                    Source::Commit {
                        commit: value(commit)?,
                        goal: value(goal)?,
                        command: value(command)?,
                    },
                    rest,
                )
            }
            [kind, session, n, rest @ ..] if kind == "task" => {
                let message = value(n)?
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or(USAGE)?;
                let (requirement, rest) = match rest {
                    [r, name, rest @ ..] if r == "--requirement" => (Some(value(name)?), rest),
                    _ => (None, rest),
                };
                (
                    Source::Task {
                        session: value(session)?,
                        message,
                        requirement,
                    },
                    rest,
                )
            }
            _ => return Err(USAGE),
        };
        let mut hidden = vec![];
        while let [flag, path, rest @ ..] = flags {
            if flag != "--hide" {
                return Err(USAGE);
            }
            hidden.push(value(path)?.to_string());
            flags = rest;
        }
        if !flags.is_empty() || hidden.is_empty() != (class == Class::Negative) {
            return Err(USAGE);
        }
        Ok(Self {
            split,
            class,
            source,
            hidden,
        })
    }

    fn import(&self) -> Import<'_> {
        let hidden = self.hidden.as_slice();
        match self.source {
            Source::Folder(folder) => Import::Folder(folder),
            Source::Commit {
                commit,
                goal,
                command,
            } => Import::Commit {
                commit,
                goal,
                command,
                hidden,
            },
            Source::Task {
                session,
                message,
                requirement,
            } => Import::Task {
                session,
                message,
                requirement,
                hidden,
            },
        }
    }
}

fn parse(args: &[OsString]) -> Result<Command<'_>, &'static str> {
    match args {
        [cmd, rest @ ..] if cmd == "add" => Ok(Command::Add(Addition::parse(rest)?)),
        [cmd, pack, rest @ ..] if cmd == "run" => {
            Ok(Command::Run(value(pack)?, run::request(rest)?))
        }
        [cmd, pack, rest @ ..] if cmd == "report" => {
            let (run, json) = match rest {
                [] => (None, false),
                [flag] if flag == "--json" => (None, true),
                [flag, id] if flag == "--run" => (Some(number(id)?), false),
                [flag, id, json] if flag == "--run" && json == "--json" => {
                    (Some(number(id)?), true)
                }
                [json, flag, id] if flag == "--run" && json == "--json" => {
                    (Some(number(id)?), true)
                }
                _ => return Err(USAGE),
            };
            Ok(Command::Report {
                pack: value(pack)?,
                run,
                json,
            })
        }
        [cmd] if cmd == "list" => Ok(Command::List),
        [cmd, id] if cmd == "show" || cmd == "remove" => {
            let id = number(id)?;
            if cmd == "show" {
                Ok(Command::Show(id))
            } else {
                Ok(Command::Remove(id))
            }
        }
        _ => Err(USAGE),
    }
}

pub(super) async fn output(args: &[OsString]) -> Result<String, String> {
    let command = parse(args)?;
    if matches!(command, Command::Run(..)) && crate::interactive::user().is_none() {
        return Err("An interactive terminal is required to start or resume an evaluation.".into());
    }
    let project = env::current_dir()
        .and_then(|dir| dir.canonicalize())
        .map_err(|_| UNAVAILABLE)?;
    let access = CloudAccess::system().map_err(|_| UNAVAILABLE)?;
    let result = match command {
        Command::Report { pack, run, json } => {
            report::display(&access.evaluation_report(&project, pack, run)?, json)
        }
        Command::Run(pack, request) => {
            let plan = access.plan_evaluation(&project, pack, request)?;
            let notice = run::notice(plan.preview());
            eprintln!("{notice}");
            let summary = access
                .run_evaluation(plan, |preview| {
                    notice == run::notice(preview)
                        && matches!(
                            crate::egress::ask(
                                "Approval covers these model requests, sandbox commands and holdout uses.",
                                "the current project"
                            ),
                            Ok(true)
                        )
                })
                .await?;
            serde_json::to_string(&summary)
        }
        Command::Add(add) => serde_json::to_string(&access.add_evaluation(
            &project,
            add.split,
            add.class,
            add.import(),
        )?),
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
    result.map_err(|_| "Cannot display evaluation metadata.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn add_requires_an_explicit_split_class_and_a_single_source() -> Result<(), &'static str> {
        let args = ["add", "holdout", "positive", "folder", "private path"].map(OsString::from);
        assert!(matches!(
            parse(&args)?,
            Command::Add(Addition {
                split: Split::Holdout,
                class: Class::Positive,
                source: Source::Folder(_),
                ..
            })
        ));
        let args = [
            "add",
            "practice",
            "negative",
            "task",
            "s",
            "3",
            "--requirement",
            "old checks",
        ]
        .map(OsString::from);
        assert!(matches!(
            parse(&args)?,
            Command::Add(Addition {
                source: Source::Task {
                    message: 3,
                    requirement: Some("old checks"),
                    ..
                },
                ..
            })
        ));
        let args = [
            "add",
            "holdout",
            "regression",
            "commit",
            "id",
            "--goal",
            "repair",
            "--command",
            "test",
            "--hide",
            "a",
            "--hide",
            "b",
        ]
        .map(OsString::from);
        let Command::Add(add) = parse(&args)? else {
            return Err("expected add");
        };
        assert_eq!(add.hidden, ["a", "b"]);
        for args in [
            &["add", "positive", "folder", "p"][..],
            &["add", "both", "negative", "folder", "p"],
            &["add", "practice", "negative", "folder", "p", "--skip"],
            &[
                "add", "holdout", "positive", "task", "s", "0", "--hide", "t",
            ],
            &[
                "add",
                "holdout",
                "positive",
                "task",
                "s",
                "1",
                "--command",
                "true",
            ],
            &[
                "add", "holdout", "negative", "task", "s", "1", "--hide", "t",
            ],
            &[
                "add",
                "holdout",
                "positive",
                "commit",
                "id",
                "--goal",
                "g",
                "--command",
                "true",
            ],
        ] {
            let args = args.iter().map(OsString::from).collect::<Vec<_>>();
            assert_eq!(parse(&args), Err(USAGE));
        }
        Ok(())
    }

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
    fn report_selects_latest_or_one_run_and_optional_json() -> Result<(), &'static str> {
        for (options, run, json) in [
            (&[][..], None, false),
            (&["--json"], None, true),
            (&["--run", "9223372036854775807"], Some(i64::MAX), false),
            (&["--run", "7", "--json"], Some(7), true),
            (&["--json", "--run", "7"], Some(7), true),
        ] {
            let args = ["report", "cart"]
                .into_iter()
                .chain(options.iter().copied())
                .map(OsString::from)
                .collect::<Vec<_>>();
            assert_eq!(
                parse(&args)?,
                Command::Report {
                    pack: "cart",
                    run,
                    json
                }
            );
        }
        Ok(())
    }

    #[test]
    fn report_rejects_ambiguous_requests_and_overrides_without_echoing_input() {
        for args in [
            &["report"][..],
            &["report", ""],
            &["report", "--json"],
            &["report", "cart", "7"],
            &["report", "cart", "--run"],
            &["report", "cart", "--run", "--json"],
            &["report", "cart", "--run", "latest"],
            &["report", "cart", "--run", "0"],
            &["report", "cart", "--run", "+1"],
            &["report", "cart", "--run", "9223372036854775808"],
            &["report", "cart", "--run", "1", "--run", "2"],
            &["report", "cart", "--json", "--json"],
            &["report", "cart", "--resume", "1"],
            &["report", "cart", "--arms", "B,D"],
            &["report", "cart", "--model", "private-name"],
            &["report", "cart", "--effort", "low"],
            &["report", "cart", "--max-usd", "1"],
            &["report", "cart", "--approve"],
        ] {
            let args = args.iter().map(OsString::from).collect::<Vec<_>>();
            assert_eq!(parse(&args), Err(USAGE));
        }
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
            &["unknown", "1"],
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
