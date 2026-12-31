//! Run the pinned RPC adapter only inside the local working copy.
use super::Agent;
use std::{collections::BTreeMap, io, time::Duration};

pub const VERSION: &str = "1.12.0";
fn private(path: &str) -> bool {
    path.split(['/', '\\']).any(|part| {
        matches!(
            part.to_ascii_lowercase().as_str(),
            ".pi" | ".agents" | ".env" | ".ievolve" | ".git"
        )
    })
}
/// Leave out profiles and settings that Pi must not load. The host keeps them
/// in its own snapshot, so a proposal never removes them.
pub(super) fn visible(files: &[(String, String)]) -> Vec<(String, String)> {
    let shown = files.iter().filter(|(path, _)| !private(path));
    shown.cloned().collect()
}
pub(super) fn launch(
    files: Vec<(String, String)>,
    folder: &str,
    limit: Duration,
) -> io::Result<Agent> {
    if files.iter().any(|(path, _)| private(path)) {
        return Err(io::Error::other("Pi must not receive project profiles."));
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
