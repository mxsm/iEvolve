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
            "permanent deletion of these entries, evidence and sessions",
        )?;
        for line in access.forget_memory(&project, &plan)?.lines {
            println!("{line}");
        }
    } else {
        for line in view.lines {
            println!("{line}");
        }
    }
    Ok(())
}
