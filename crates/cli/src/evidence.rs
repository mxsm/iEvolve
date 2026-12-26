use ievolve_runtime::{CloudAccess, EVIDENCE_NOTICE};
use std::{env, error::Error, ffi::OsString};

pub(super) fn run(args: &[OsString]) -> Result<(), Box<dyn Error>> {
    let client = CloudAccess::system()?;
    let root = env::current_dir()?.canonicalize()?;
    let args = args
        .iter()
        .map(|a| a.to_str().ok_or(super::USAGE))
        .collect::<Result<Vec<_>, _>>()?;
    match args.as_slice() {
        ["status"] => println!(
            "{}",
            if client.collecting(&root)? {
                "on"
            } else {
                "off"
            }
        ),
        ["on"] => {
            super::egress::confirm(
                &format!("Project {root:?}\n{EVIDENCE_NOTICE}"),
                "this project",
            )?;
            client.set_collection(&root, true)?;
        }
        ["off"] => client.set_collection(&root, false)?,
        ["export"] | ["search", _] => {
            for entry in client.evidence(&root, args.get(1).copied())? {
                println!("{}", serde_json::to_string(&entry)?);
            }
        }
        _ => return Err(super::USAGE.into()),
    }
    Ok(())
}
