use crate::args::{ClassArg, Eval, EvalSource, SplitArg, usage};
use ievolve_runtime::{
    CloudAccess,
    eval::{Class, Import, Split},
};
use std::{error::Error, path::Path};

mod report;
mod run;

const UNAVAILABLE: &str = "Cannot open the project's evaluation catalog.";

/// Only a negative task has nothing to hide from the agent.
fn import(class: ClassArg, source: &EvalSource) -> Result<Import<'_>, clap::Error> {
    let (import, hidden) = match source {
        EvalSource::Folder { folder } => return Ok(Import::Folder(folder)),
        EvalSource::Commit {
            commit,
            goal,
            command,
            hidden,
        } => (
            Import::Commit {
                commit,
                goal,
                command,
                hidden: &hidden.files,
            },
            hidden,
        ),
        EvalSource::Task {
            session,
            message,
            requirement,
            hidden,
        } => (
            Import::Task {
                session,
                message: *message,
                requirement: requirement.as_deref(),
                hidden: &hidden.files,
            },
            hidden,
        ),
    };
    match (class, hidden.files.is_empty()) {
        (ClassArg::Negative, false) => Err(usage("A negative task cannot use --hide")),
        (ClassArg::Positive | ClassArg::Regression, true) => {
            Err(usage("Name each test that shows the answer with --hide"))
        }
        _ => Ok(import),
    }
}

pub(super) async fn output(project: &Path, command: &Eval) -> Result<String, Box<dyn Error>> {
    // Reject inconsistent arguments before opening the catalog.
    let import = match command {
        Eval::Add { class, source, .. } => Some(import(*class, source)?),
        _ => None,
    };
    let request = match command {
        Eval::Run(run) => Some(run::request(run)?),
        _ => None,
    };
    if request.is_some() && crate::interactive::user(false, vec![]).is_none() {
        return Err("An interactive terminal is required to start or resume an evaluation.".into());
    }
    let access = CloudAccess::system().map_err(|_| UNAVAILABLE)?;
    let result = match (command, import, request) {
        (Eval::Report { pack, run, json }, ..) => {
            report::display(&access.evaluation_report(project, pack, *run)?, *json)
        }
        (Eval::Run(run), _, Some(request)) => {
            let plan = access.plan_evaluation(project, &run.pack, request)?;
            let notice = run::notice(plan.preview());
            eprintln!("{notice}");
            let summary = access
                .run_evaluation(plan, |preview| {
                    notice == run::notice(preview)
                        && matches!(
                            crate::confirm::ask(
                                "Approval covers these model requests, local commands with your file and network access and holdout uses.",
                                "the current project"
                            ),
                            Ok(true)
                        )
                })
                .await?;
            serde_json::to_string(&summary)
        }
        (Eval::Add { split, class, .. }, Some(import), _) => {
            eprintln!("Task validation runs local commands with your file and network access.");
            serde_json::to_string(&access.add_evaluation(
                project,
                match split {
                    SplitArg::Practice => Split::Practice,
                    SplitArg::Holdout => Split::Holdout,
                },
                match class {
                    ClassArg::Positive => Class::Positive,
                    ClassArg::Negative => Class::Negative,
                    ClassArg::Regression => Class::Regression,
                },
                import,
            )?)
        }
        (Eval::List, ..) => {
            serde_json::to_string(&access.evaluations(project).map_err(|_| UNAVAILABLE)?)
        }
        (Eval::Show(entry), ..) => {
            let details = access
                .show_evaluation(project, entry.id)
                .map_err(|_| "Cannot read this evaluation in the current project.")?;
            serde_json::to_string(&details)
        }
        (Eval::Remove(entry), ..) => {
            access
                .remove_evaluation(project, entry.id)
                .map_err(|_| "Cannot remove this evaluation in the current project.")?;
            serde_json::to_string(&serde_json::json!({ "removed": entry.id }))
        }
        // `import` and `request` always match their commands.
        (Eval::Add { .. } | Eval::Run(_), ..) => return Err(UNAVAILABLE.into()),
    };
    result.map_err(|_| "Cannot display evaluation metadata.".into())
}

#[cfg(test)]
fn parsed(args: &[&str]) -> Result<Eval, clap::Error> {
    let args = ["eval"].iter().chain(args).map(Into::into);
    let command = match crate::args::parse(args)?.command {
        Some(crate::args::Command::Eval(eval)) => eval,
        _ => return Err(usage("expected an eval command")),
    };
    if let Eval::Add { class, source, .. } = &command {
        import(*class, source)?;
    }
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_requires_an_explicit_split_class_and_a_single_source() -> Result<(), clap::Error> {
        assert!(matches!(
            parsed(&["add", "holdout", "positive", "folder", "private path"])?,
            Eval::Add {
                split: SplitArg::Holdout,
                class: ClassArg::Positive,
                source: EvalSource::Folder { folder },
            } if folder == Path::new("private path")
        ));
        assert!(matches!(
            parsed(&[
                "add",
                "practice",
                "negative",
                "task",
                "s",
                "3",
                "--requirement",
                "old checks",
            ])?,
            Eval::Add {
                source: EvalSource::Task {
                    message: 3,
                    requirement: Some(name),
                    ..
                },
                ..
            } if name == "old checks"
        ));
        let commit = [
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
        ];
        assert!(matches!(
            parsed(&commit)?,
            Eval::Add { source: EvalSource::Commit { hidden, .. }, .. } if hidden.files == ["a", "b"]
        ));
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
            assert!(parsed(args).is_err(), "{args:?}");
        }
        Ok(())
    }

    #[test]
    fn accepts_listing_and_a_single_positive_task_number() -> Result<(), clap::Error> {
        assert!(matches!(parsed(&["list"])?, Eval::List));
        assert!(matches!(parsed(&["show", "1"])?, Eval::Show(entry) if entry.id == 1));
        assert!(matches!(
            parsed(&["remove", "9223372036854775807"])?,
            Eval::Remove(entry) if entry.id == i64::MAX
        ));
        Ok(())
    }

    #[test]
    fn report_selects_latest_or_one_run_and_optional_json() -> Result<(), clap::Error> {
        for (options, expected) in [
            (&[][..], (None, false)),
            (&["--json"], (None, true)),
            (&["--run", "9223372036854775807"], (Some(i64::MAX), false)),
            (&["--run", "7", "--json"], (Some(7), true)),
            (&["--json", "--run", "7"], (Some(7), true)),
        ] {
            let args = [&["report", "cart"], options].concat();
            assert!(matches!(
                parsed(&args)?,
                Eval::Report { pack, run, json } if pack == "cart" && (run, json) == expected
            ));
        }
        Ok(())
    }

    #[test]
    fn report_rejects_ambiguous_requests_and_overrides() {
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
            assert!(parsed(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn rejects_unknown_actions_and_extra_arguments() {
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
            assert!(parsed(args).is_err(), "{args:?}");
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
                assert!(parsed(&[cmd, id]).is_err(), "{cmd} {id:?}");
            }
        }
    }
}
