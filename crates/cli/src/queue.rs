use crate::args::{Queue, QueueAction};
use ievolve_runtime::{CloudAccess, background::Control};
use std::{error::Error, path::Path};

pub(super) async fn run(project: &Path, command: Queue) -> Result<(), Box<dyn Error>> {
    let action = match command {
        Queue::Action(action) => action,
        Queue::Reject { id, reason } => {
            CloudAccess::system()?.reject_proposal(project, id, &reason)?;
            println!("Rejected proposal #{id}.");
            return Ok(());
        }
    };
    let (control, notice) = match action {
        QueueAction::Practice => {
            let state = CloudAccess::system()?.practice(project, None).await?;
            println!("{state:?}");
            return Ok(());
        }
        QueueAction::History => {
            println!(
                "{}",
                serde_json::to_string(&CloudAccess::system()?.pack_history(project)?)?
            );
            return Ok(());
        }
        QueueAction::Proposals => {
            println!(
                "{}",
                serde_json::to_string(&CloudAccess::system()?.proposals(project)?)?
            );
            return Ok(());
        }
        QueueAction::Rejections => {
            println!(
                "{}",
                serde_json::to_string(&CloudAccess::system()?.pack_rejections(project)?)?
            );
            return Ok(());
        }
        QueueAction::Retrospect => {
            let state = CloudAccess::system()?.retrospect(project, None).await?;
            println!("{state:?}");
            return Ok(());
        }
        QueueAction::Reviews => {
            let reports = CloudAccess::system()?.retrospectives(project)?;
            println!("{}", serde_json::to_string(&reports)?);
            return Ok(());
        }
        QueueAction::Consolidate => {
            let state = CloudAccess::system()?
                .consolidate(project, true, None)
                .await?;
            println!("{state:?}");
            return Ok(());
        }
        QueueAction::Status => (None, None),
        QueueAction::On => (
            Some(Control::Enable),
            Some(
                "Enable local-first background work while iEvolve is open. Practice can run programs automatically with your file and network access. Saved pack drafts retain their source evidence beyond 30 days. This does not enable evidence collection or cloud access.",
            ),
        ),
        QueueAction::Off => (Some(Control::Disable), None),
        QueueAction::Pause => (Some(Control::Pause), None),
        QueueAction::Resume => (Some(Control::Resume), None),
        QueueAction::Clear => (
            Some(Control::Clear),
            Some(
                "Discard pending work for this project. Cleared jobs will not be scheduled again. Daily spending remains recorded.",
            ),
        ),
        QueueAction::AllowCloud => (
            Some(Control::AllowCloud),
            Some(concat!(
                "Allow background jobs to send project evidence and examples to OpenAI ",
                "(api.openai.com) when the local model is unavailable.\n",
                "For practice on catalog tasks, iEvolve may also send task goals, initial files, ",
                "tool output, memories approved for cloud use and the proposed pack.\n",
                "This may incur charges under the shared daily limit of USD 0.50. ",
                "Project OpenAI permission is also required. Revoke with 'ievolve queue revoke-cloud'.",
            )),
        ),
        QueueAction::RevokeCloud => (Some(Control::RevokeCloud), None),
    };
    if let Some(notice) = notice {
        super::confirm::confirm(&format!("Project {project:?}\n{notice}"), "this project")?;
    }
    let access = CloudAccess::system()?;
    let queue = access.background(project)?;
    if let Some(control) = control {
        queue.control(control)?;
    }
    println!("{}", serde_json::to_string(&queue.status()?)?);
    Ok(())
}
