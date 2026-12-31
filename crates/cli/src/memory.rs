use crate::args::{MemoryCommand, Remember};
use ievolve_runtime::CloudAccess;
use std::{error::Error, path::Path};

pub(super) fn remember(project: &Path, entry: &Remember) -> Result<(), Box<dyn Error>> {
    apply(project, &format!("/remember {}", entry.entry.join(" ")))
}

pub(super) fn run(project: &Path, command: Option<&MemoryCommand>) -> Result<(), Box<dyn Error>> {
    apply(project, &line(command.unwrap_or(&MemoryCommand::List)))
}

/// The runtime reads the same text that a user types in the interface.
fn line(command: &MemoryCommand) -> String {
    use MemoryCommand::*;
    let text = match command {
        List => "list".into(),
        Export => "export".into(),
        Status => "status".into(),
        On => "on".into(),
        Off => "off".into(),
        Show(entry) => format!("show {}", entry.id),
        Source(entry) => format!("source {}", entry.id),
        Used { session } => format!("used {session}"),
        Pin(entry) => format!("pin {}", entry.id),
        Unpin(entry) => format!("unpin {}", entry.id),
        Local(entry) => format!("local {}", entry.id),
        Candidate { evidence, entry } => format!("candidate {evidence} {}", entry.join(" ")),
        Confirm(entry) => format!("confirm {}", entry.id),
        Keep(entry) => format!("keep {}", entry.id),
        Correct { id, entry } => format!("correct {id} {}", entry.join(" ")),
        Set { id, field, value } => format!("set {id} {field} {}", value.join(" ")),
        Check(entry) => format!("check {}", entry.id),
        Done(entry) => format!("done {}", entry.id),
        Delete(entry) => format!("delete {}", entry.id),
        #[cfg(feature = "learning")]
        Candidates => "candidates".into(),
        #[cfg(feature = "learning")]
        ConfirmProposal(proposals) => format!("confirm-proposal {}", proposals.list()),
        #[cfg(feature = "learning")]
        EditProposal { id, confirm } => {
            format!("edit-proposal {id} --confirm {}", confirm.join(" "))
        }
        #[cfg(feature = "learning")]
        IgnoreProposal(proposals) => format!("ignore-proposal {}", proposals.list()),
        #[cfg(feature = "learning")]
        UndoBatch { batch } => format!("undo-batch {batch}"),
    };
    format!("/memory {text}")
}

fn apply(project: &Path, line: &str) -> Result<(), Box<dyn Error>> {
    let access = CloudAccess::system()?;
    let view = access.memory_command(project, line)?;
    if let Some(plan) = view.deletion {
        super::confirm::confirm(
            &view.lines.join("\n"),
            "permanent deletion of these entries, evidence and conversations",
        )?;
        let notes = !plan.notes.is_empty()
            && super::confirm::ask(
                "The unconfirmed notes listed above can be deleted too.",
                "these notes",
            )?;
        for line in access.forget_memory(project, &plan, notes)?.lines {
            println!("{line}");
        }
    } else {
        for line in view.lines {
            println!("{line}");
        }
        if let Some(check) = view.check {
            let notice = format!(
                "Run this {} command locally with your file and network access?\n{}",
                check.shell().name(),
                check.command()
            );
            if super::confirm::ask(&notice, "this check")? {
                for line in access.run_memory_check(project, check)?.lines {
                    println!("{line}");
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::{Command, parse};

    #[test]
    fn commands_reach_the_runtime_with_the_words_the_user_typed() -> Result<(), Box<dyn Error>> {
        let cases = [
            "list",
            "export",
            "status",
            "on",
            "off",
            "show 1",
            "source 1",
            "used session",
            "pin 2",
            "unpin 2",
            "local 2",
            "candidate 7 Protocol | clients | v1 | Keep - and --old readers",
            "confirm 3",
            "keep 3",
            "correct 1 Keep old readers and writers working",
            "correct 1 --flags stay as text",
            "set 1 kind decision",
            "set 1 except Clients that were released before v1",
            "set 1 check command cargo test -p client",
            "set 5 when 2027-01-05",
            "check 1",
            "done 5",
            "delete 1",
            #[cfg(feature = "learning")]
            "candidates",
            #[cfg(feature = "learning")]
            "confirm-proposal 1 2 3",
            #[cfg(feature = "learning")]
            "ignore-proposal 4",
            #[cfg(feature = "learning")]
            "edit-proposal 4 --confirm Keep v1 - always",
            #[cfg(feature = "learning")]
            "undo-batch 2",
        ];
        for text in cases {
            let args = ["memory"].into_iter().chain(text.split(' '));
            let Some(Command::Memory(memory)) = parse(args.map(Into::into))?.command else {
                return Err("expected a memory command".into());
            };
            let command = memory.command.ok_or("missing action")?;
            assert_eq!(line(&command), format!("/memory {text}"));
        }
        let Some(Command::Memory(memory)) = parse(["memory".into()])?.command else {
            return Err("expected a memory command".into());
        };
        assert!(memory.command.is_none());
        for bad in [
            "show",
            "show 0",
            "show x",
            "pin 1 2",
            "set 1 color red",
            "unknown",
        ] {
            let args = ["memory"].into_iter().chain(bad.split(' '));
            assert!(parse(args.map(Into::into)).is_err(), "{bad}");
        }
        Ok(())
    }
}
