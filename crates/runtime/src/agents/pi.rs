//! Run the pinned RPC adapter only inside the shared sandbox.
use super::Agent;
use std::{collections::BTreeMap, io, time::Duration};

pub const VERSION: &str = "1.12.0";
pub(super) fn suitable(files: &[(String, String)]) -> bool {
    files.iter().all(|(path, _)| {
        !path.split(['/', '\\']).any(|part| {
            matches!(
                part.to_ascii_lowercase().as_str(),
                ".pi" | ".agents" | ".env" | ".ievolve" | ".git"
            )
        })
    })
}
pub(super) fn launch(
    files: Vec<(String, String)>,
    folder: &str,
    limit: Duration,
) -> io::Result<Agent> {
    if !suitable(&files) {
        return Err(io::Error::other(
            "Remove project profiles from the staged files before launching Pi.",
        ));
    }
    let args = [
        "/usr/bin/python3",
        "-I",
        "-B",
        "-S",
        "-c",
        include_str!("pi/start.py"),
        folder,
        include_str!("pi/guard.js"),
    ]
    .map(String::from);
    Agent::open_proxied(files, &args, &BTreeMap::new(), &[folder.to_owned()], limit)
}
mod rpc;
pub(super) use rpc::drive;

#[cfg(test)]
pub(super) mod tests;
