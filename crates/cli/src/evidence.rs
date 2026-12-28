use crate::args::Evidence;
use ievolve_runtime::{CloudAccess, EVIDENCE_NOTICE};
use std::{error::Error, path::Path};

pub(super) fn run(root: &Path, command: &Evidence) -> Result<(), Box<dyn Error>> {
    let client = CloudAccess::system()?;
    match command {
        Evidence::Status => println!(
            "{}",
            if client.collecting(root)? {
                "on"
            } else {
                "off"
            }
        ),
        Evidence::On => {
            super::confirm::confirm(
                &format!("Project {root:?}\n{EVIDENCE_NOTICE}"),
                "this project",
            )?;
            client.set_collection(root, true)?;
        }
        Evidence::Off => client.set_collection(root, false)?,
        Evidence::Export | Evidence::Search { .. } => {
            let query = match command {
                Evidence::Search { query } => Some(query.as_str()),
                _ => None,
            };
            for entry in client.evidence(root, query)? {
                println!("{}", serde_json::to_string(&entry)?);
            }
        }
    }
    Ok(())
}
