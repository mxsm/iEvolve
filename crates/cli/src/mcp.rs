use crate::args::Mcp;
use ievolve_runtime::CloudAccess;
use std::{error::Error, path::Path};

pub(super) async fn run(project: &Path, command: &Mcp) -> Result<(), Box<dyn Error>> {
    let access = CloudAccess::system()?;
    match command {
        Mcp::Status => {
            for line in access.mcp_status(project)? {
                println!("{line}");
            }
        }
        Mcp::Approve { server, env } => {
            let plan = access.mcp_plan(project, server, env)?;
            super::confirm::confirm(plan.notice(), &format!("project {project:?}"))?;
            access.mcp_approve(project, &plan)?;
            println!("MCP configuration approved. Tool rules start empty.");
        }
        Mcp::Revoke { server } => {
            access.mcp_revoke(project, server)?;
            println!("MCP approval revoked.");
        }
        Mcp::Rule {
            server,
            tool,
            effect,
            seconds,
        } => {
            if effect == "read" {
                super::confirm::confirm(
                    &format!(
                        "Register {server:?} / {tool:?} as read-only for {seconds} seconds per call. In automatic mode, local calls can run without a prompt."
                    ),
                    &format!("project {project:?}"),
                )?;
            }
            access.mcp_rule(project, server, tool, effect, *seconds)?;
            println!("MCP tool rule saved.");
        }
        Mcp::Tools { server } => {
            for line in access.mcp_tools(project, server).await? {
                println!("{line:?}");
            }
        }
    }
    Ok(())
}
