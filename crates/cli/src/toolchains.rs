use ievolve_runtime::CloudAccess;
use std::{env, error::Error, ffi::OsString};

pub(super) fn run(args: &[OsString]) -> Result<(), Box<dyn Error>> {
    let args = args
        .iter()
        .map(|a| a.to_str().ok_or(super::USAGE))
        .collect::<Result<Vec<_>, _>>()?;
    let project = env::current_dir()?.canonicalize()?;
    let access = CloudAccess::system()?;
    match args.as_slice() {
        ["status"] => println!(
            "{}",
            serde_json::to_string(&access.sandbox_tools(&project)?)?
        ),
        ["clear"] => {
            access.set_sandbox_tools(&project, &[])?;
            println!("Commands can no longer read extra folders.");
        }
        ["set", folders @ ..] if !folders.is_empty() => {
            let folders: Vec<_> = folders.iter().map(|s| s.to_string()).collect();
            super::egress::confirm(
                &format!(
                    "Replace the folders that sandboxed commands can read.\n{folders:?}\nCommands in every project get read-only access to everything inside. Their output can contain it and is sent to the selected model."
                ),
                "commands in every project",
            )?;
            access.set_sandbox_tools(&project, &folders)?;
            println!("Sandbox folders saved.");
        }
        _ => return Err(super::USAGE.into()),
    }
    Ok(())
}
