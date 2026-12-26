use ievolve_runtime::CloudAccess;
use std::{env, error::Error, ffi::OsString};

pub(super) async fn run(args: &[OsString]) -> Result<(), Box<dyn Error>> {
    let args = args
        .iter()
        .map(|s| s.to_str().ok_or(super::USAGE))
        .collect::<Result<Vec<_>, _>>()?;
    let project = env::current_dir()?.canonicalize()?;
    let access = CloudAccess::system()?;
    match args.as_slice() {
        ["status"] => {
            for line in access.mcp_status(&project)? {
                println!("{line}");
            }
        }
        ["approve", name, variables @ ..] => {
            let env = variables.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            let plan = access.mcp_plan(&project, name, &env)?;
            super::egress::confirm(plan.notice(), &format!("project {project:?}"))?;
            access.mcp_approve(&project, &plan)?;
            println!("MCP configuration approved. Tool rules start empty.");
        }
        ["revoke", name] => {
            access.mcp_revoke(&project, name)?;
            println!("MCP approval revoked.");
        }
        ["rule", server, tool, effect, seconds] => {
            let seconds = seconds.parse()?;
            if *effect == "read" {
                super::egress::confirm(
                    &format!(
                        "Register {server:?} / {tool:?} as read-only for {seconds} seconds per call. In automatic mode, local calls can run without a prompt."
                    ),
                    &format!("project {project:?}"),
                )?;
            }
            access.mcp_rule(&project, server, tool, effect, seconds)?;
            println!("MCP tool rule saved.");
        }
        ["tools", server] => {
            for line in access.mcp_tools(&project, server).await? {
                println!("{line:?}");
            }
        }
        _ => return Err(super::USAGE.into()),
    }
    Ok(())
}
