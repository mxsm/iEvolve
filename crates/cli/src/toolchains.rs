use crate::args::Tools;
use ievolve_runtime::CloudAccess;
use std::{error::Error, path::Path};

pub(super) fn run(project: &Path, command: &Tools) -> Result<(), Box<dyn Error>> {
    let access = CloudAccess::system()?;
    match command {
        Tools::Status => println!(
            "{}",
            serde_json::to_string(&access.sandbox_tools(project)?)?
        ),
        Tools::Clear => {
            access.set_sandbox_tools(project, &[])?;
            println!("Commands can no longer read extra folders.");
        }
        Tools::Set { folders } => {
            super::confirm::confirm(
                &format!(
                    "Replace the folders that sandboxed commands can read.\n{folders:?}\nCommands in every project get read-only access to everything inside. Their output can contain it and is sent to the selected model."
                ),
                "commands in every project",
            )?;
            access.set_sandbox_tools(project, folders)?;
            println!("Sandbox folders saved.");
        }
    }
    Ok(())
}
