use ievolve_runtime::CloudAccess;
use std::{env, error::Error, ffi::OsString};

pub(super) fn run(args: &[OsString]) -> Result<(), Box<dyn Error>> {
    let project = env::current_dir()?.canonicalize()?;
    let text = args
        .iter()
        .map(|s| s.to_str().ok_or(super::USAGE))
        .collect::<Result<Vec<_>, _>>()?
        .join(" ");
    let access = CloudAccess::system()?;
    let view = access.memory_command(&project, &format!("/{text}"))?;
    if let Some(plan) = view.deletion {
        super::egress::confirm(
            &view.lines.join("\n"),
            "permanent deletion of these entries, evidence and conversations",
        )?;
        let notes = !plan.notes.is_empty()
            && super::egress::ask(
                "The unconfirmed notes listed above can be deleted too.",
                "these notes",
            )?;
        for line in access.forget_memory(&project, &plan, notes)?.lines {
            println!("{line}");
        }
    } else {
        for line in view.lines {
            println!("{line}");
        }
        if let Some(check) = view.check {
            let notice = format!(
                "Run this command in the sandbox, on a copy of the project and without network access?\n{}",
                check.command
            );
            if super::egress::ask(&notice, "this check")? {
                for line in access.run_memory_check(&project, &check)?.lines {
                    println!("{line}");
                }
            }
        }
    }
    Ok(())
}
