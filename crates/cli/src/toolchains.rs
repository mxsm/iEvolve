use crate::args::Tools;
use ievolve_runtime::CloudAccess;
use std::{error::Error, path::Path};

pub(super) fn run(project: &Path, command: &Tools) -> Result<(), Box<dyn Error>> {
    let access = CloudAccess::system()?;
    match command {
        Tools::Status => println!("{}", serde_json::to_string(&access.tool_folders(project)?)?),
        Tools::Clear => {
            access.set_tool_folders(project, &[])?;
            println!("Removed extra program folders from the command PATH.");
        }
        Tools::Set { folders } => {
            // Do not probe any directory on a non-interactive request. The
            // confirmation routine still prints the scope before refusing it.
            #[cfg(windows)]
            let grant = super::confirm::attended()
                .then(|| ievolve_runtime::ToolGrant::prepare(folders))
                .transpose()?;
            super::confirm::confirm(
                &format!(
                    "Replace the program folders added to the command PATH.\n{folders:?}\nPrograms in these folders may run with your file and network access for any project. Output can be sent to the selected model."
                ),
                "commands in every project",
            )?;
            #[cfg(windows)]
            access.approve_tool_folders(project, &grant.ok_or("No tool folders reviewed.")?)?;
            #[cfg(not(windows))]
            access.set_tool_folders(project, folders)?;
            println!("Command tool folders saved.");
        }
    }
    Ok(())
}
