//! The user reviews one immutable version and the latest authenticated report
//! for that version. No project lock stays open while waiting for an answer.
use super::{SavedPack, Version, catalog};
use crate::{
    CloudAccess,
    eval::{Behavior, Report},
};
use ievolve_store::{
    Store,
    packs::{ApprovalTarget, TRIAL_USES},
};
use std::path::Path;
mod terminal;
#[cfg(test)]
mod tests;

const NO_REPORT: &str =
    "Insufficient evidence. Complete an independent evaluation for this pack version.";
const CHANGED: &str = "The pack, report or project changed. Review it again.";
const NOT_READY: &str =
    "Select a verified trial version that has triggered on at least three different tasks.";

struct Preview {
    pack: SavedPack,
    previous: Option<SavedPack>,
    report: Report,
    commands: Vec<(String, String)>,
    uses: u32,
    target: ApprovalTarget,
    confirm: bool,
    requested: Option<u32>,
}

fn selected(
    store: &Store,
    id: &str,
    requested: Option<u32>,
    confirm: bool,
) -> Result<Version, String> {
    let versions = if confirm {
        store.active_packs()
    } else {
        store.pack_versions()
    }
    .map_err(|_| CHANGED)?;
    versions
        .into_iter()
        .find(|v| v.id == id && requested.is_none_or(|n| v.version == n))
        .ok_or_else(|| {
            if confirm {
                NOT_READY
            } else {
                "No such pack version in this project."
            }
            .into()
        })
}

impl CloudAccess {
    fn preview_decision(
        &self,
        project: &Path,
        id: &str,
        requested: Option<u32>,
        confirm: bool,
    ) -> Result<Preview, String> {
        let store = self.project_store(project).map_err(|_| CHANGED)?;
        let version = selected(&store, id, requested, confirm)?;
        let source = catalog::read(&store, &version)?;
        let target = store
            .approval_target(id, version.version)
            .map_err(|_| NO_REPORT)?;
        let saved = store.evaluation_run(target.run).map_err(|_| NO_REPORT)?;
        let report = Report::from_saved(&version, &saved)?;
        match report.decision.behavior {
            Behavior::InsufficientEvidence => return Err(NO_REPORT.into()),
            Behavior::Failed => {
                return Err("This version did not pass behavior verification.".into());
            }
            Behavior::Verified => {}
        }
        if confirm {
            if version.state != "canary"
                || target.decision.is_none()
                || target.active != Some(version.version)
                || target.uses < TRIAL_USES
            {
                return Err(NOT_READY.into());
            }
        } else if target.decision.is_some()
            || !matches!(
                version.state.as_str(),
                "draft" | "practiced" | "behavior_verified" | "canary" | "active"
            )
        {
            return Err("This version is not eligible for a new approval.".into());
        }
        let pack = super::parse(&source)?;
        let commands = pack
            .commands()
            .map(|(name, text)| (name.to_owned(), text.to_owned()))
            .collect();
        let previous = if let Some(parent) = version.parent_version {
            let older = selected(&store, id, Some(parent), false)?;
            Some(SavedPack {
                source: catalog::read(&store, &older)?,
                version: older,
            })
        } else {
            None
        };
        Ok(Preview {
            pack: SavedPack { version, source },
            previous,
            report,
            commands,
            uses: target.uses,
            target,
            confirm,
            requested,
        })
    }

    fn commit_decision(&self, project: &Path, review: &Preview) -> Result<Version, String> {
        let store = self.project_store(project).map_err(|_| CHANGED)?;
        let expected = &review.target;
        let version = selected(
            &store,
            &review.pack.version.id,
            review.requested,
            review.confirm,
        )?;
        if version != expected.version
            || store
                .approval_target(&version.id, version.version)
                .map_err(|_| CHANGED)?
                != *expected
        {
            return Err(CHANGED.into());
        }
        catalog::read(&store, &version)?;
        let saved = store.evaluation_run(expected.run).map_err(|_| CHANGED)?;
        let report = Report::from_saved(&version, &saved)?;
        if report.decision.behavior != Behavior::Verified
            || report.decision != review.report.decision
        {
            return Err(CHANGED.into());
        }
        if review.confirm {
            store.confirm_pack(expected, &saved)
        } else {
            store.approve_pack(
                expected,
                &saved,
                report.decision.benefit == crate::eval::Benefit::Proven,
            )
        }
        .map_err(|error| match error {
            ievolve_store::StoreError::PackLimit => format!(
                "This project already has {} trial or active packs. Disable one before approving another.",
                ievolve_store::packs::PACK_LIMIT
            ),
            _ => CHANGED.into(),
        })
    }
}

#[cfg(test)]
pub(crate) fn test_canary(
    owner: &CloudAccess,
    project: &Path,
    version: &Version,
) -> Result<(), Box<dyn std::error::Error>> {
    crate::eval::approval_fixture(owner, project, version, true)?;
    let preview = owner.preview_decision(project, &version.id, Some(version.version), false)?;
    owner.commit_decision(project, &preview)?;
    Ok(())
}
