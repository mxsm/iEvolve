//! Attribute a failure only when removing packs is the sole relevant change.
use super::{CloudAccess, Path, Result, invalid};
use crate::verification::Verification;
use ievolve_supervisor::PackFailure;
use ievolve_workspace::Snapshot;
use sha2::{Digest, Sha256};

fn tools(verification: &Verification) -> Result<[u8; 32]> {
    let folders = &verification.changes.gate.commands.tools;
    Ok(Sha256::digest(serde_json::to_vec(folders).map_err(invalid)?).into())
}

pub(crate) fn remember(
    verification: &Verification,
    message: usize,
    id: &str,
    snapshot: Snapshot,
) -> Result<()> {
    let changes = &verification.changes;
    if changes.gate.commands.control.cancelled() || changes.version()? != snapshot {
        return Ok(());
    }
    let mut session = verification.log.session.lock().map_err(invalid)?;
    if session.checks() == verification.required {
        session.record_pack_failure(id, message, &snapshot.to_string(), tools(verification)?)?;
    }
    Ok(())
}

/// Check both ends of this continuation and the live workspace. A checkpoint
/// alone cannot detect a concurrent edit after it was taken.
fn unchanged(proof: &PackFailure, verification: &Verification, message: usize) -> Result<bool> {
    let changes = &verification.changes;
    if changes.gate.commands.control.cancelled()
        || changes.changed()?.0 != 0
        || proof.checks.is_empty()
        || proof.checks != verification.required
        || proof.tools != tools(verification)?
    {
        return Ok(false);
    }
    let endpoints = verification
        .log
        .session
        .lock()
        .map_err(invalid)?
        .undo_target(message);
    Ok(
        endpoints.is_ok_and(|(before, after)| before == proof.snapshot && after == before)
            && changes.version()?.to_string() == proof.snapshot,
    )
}

pub(crate) fn should_verify(
    access: &CloudAccess,
    project: &Path,
    verification: &Verification,
    message: usize,
    proof: &PackFailure,
) -> Result<bool> {
    if !unchanged(proof, verification, message)? {
        return Ok(false);
    }
    let pin = &proof.pin;
    let store = access.project_store(project)?;
    Ok(store
        .pinned_approval(&pin.id, pin.version, &pin.content_sha)
        .map_err(invalid)?
        .is_some_and(|(v, id)| {
            matches!(v.state.as_str(), "active" | "canary") && id == proof.approval
        }))
}

pub(crate) fn suspend(
    access: &CloudAccess,
    project: &Path,
    verification: &Verification,
    message: usize,
    proof: &PackFailure,
    verified: Snapshot,
) -> Result<()> {
    if verified.to_string() != proof.snapshot || !unchanged(proof, verification, message)? {
        return Ok(());
    }
    let pin = &proof.pin;
    // The store rechecks the exact selected approval inside its transaction.
    access
        .project_store(project)?
        .suspend_pack_failure(&pin.id, pin.version, &pin.content_sha, &proof.approval)
        .map_err(invalid)?;
    Ok(())
}
