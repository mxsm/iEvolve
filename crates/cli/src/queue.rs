use ievolve_runtime::{CloudAccess, background::Control};
use std::{env, error::Error, ffi::OsString};

const USAGE: &str = "Usage: ievolve queue status|on|off|pause|resume|clear|allow-cloud|revoke-cloud|consolidate|retrospect|reviews";

pub(super) async fn run(args: &[OsString]) -> Result<(), Box<dyn Error>> {
    let [arg] = args else {
        return Err(USAGE.into());
    };
    let project = env::current_dir()?.canonicalize()?;
    let command = arg.to_str().ok_or(USAGE)?;
    let (control, notice) = match command {
        "retrospect" => {
            let state = CloudAccess::system()?.retrospect(&project, None).await?;
            println!("{state:?}");
            return Ok(());
        }
        "reviews" => {
            let reports = CloudAccess::system()?.retrospectives(&project)?;
            println!("{}", serde_json::to_string(&reports)?);
            return Ok(());
        }
        "consolidate" => {
            let state = CloudAccess::system()?
                .consolidate(&project, true, None)
                .await?;
            println!("{state:?}");
            return Ok(());
        }
        "status" => (None, None),
        "on" => (
            Some(Control::Enable),
            Some(
                "Enable local-first background work while iEvolve is open. This does not enable evidence collection or cloud access.",
            ),
        ),
        "off" => (Some(Control::Disable), None),
        "pause" => (Some(Control::Pause), None),
        "resume" => (Some(Control::Resume), None),
        "clear" => (
            Some(Control::Clear),
            Some(
                "Discard pending work for this project. Cleared jobs will not be scheduled again. Daily spending remains recorded.",
            ),
        ),
        "allow-cloud" => (
            Some(Control::AllowCloud),
            Some(
                "Allow background jobs to send project evidence and examples to OpenAI (api.openai.com) when the local model is unavailable. This may incur charges under the shared daily limit of USD 0.50. Project OpenAI permission is also required. Revoke with 'ievolve queue revoke-cloud'.",
            ),
        ),
        "revoke-cloud" => (Some(Control::RevokeCloud), None),
        _ => return Err(USAGE.into()),
    };
    if let Some(notice) = notice {
        super::egress::confirm(&format!("Project {project:?}\n{notice}"), "this project")?;
    }
    let access = CloudAccess::system()?;
    let queue = access.background(&project)?;
    if let Some(control) = control {
        queue.control(control)?;
    }
    println!("{}", serde_json::to_string(&queue.status()?)?);
    Ok(())
}
