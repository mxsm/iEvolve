//! Bind live replies to the authority held when this turn started.
use super::{Dialog, RunError};
use crate::{CloudAccess, NativeProvider, desktop::TurnReview};
use secrecy::ExposeSecret;
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub(super) struct Grant {
    access: CloudAccess,
    project: PathBuf,
    provider: NativeProvider,
    revision: [u8; 16],
    // Private and transient. Never serialize this or include it in a prompt.
    credential: [u8; 32],
}

fn denied() -> RunError {
    RunError {
        code: "project_consent_required".into(),
    }
}

fn missing() -> RunError {
    RunError {
        code: "credential_unavailable".into(),
    }
}

fn credential(access: &CloudAccess, provider: NativeProvider) -> Result<[u8; 32], RunError> {
    let key = access
        .credentials
        .get(provider.id())
        .map_err(|_| missing())?;
    Ok(Sha256::digest(key.expose_secret().as_bytes()).into())
}

impl Grant {
    pub(super) fn check_policy(&self) -> Result<(), RunError> {
        if self
            .access
            .grant_revision(&self.project, self.provider)
            .ok()
            != Some(self.revision)
        {
            return Err(denied());
        }
        Ok(())
    }

    pub(super) fn check(&self) -> Result<(), RunError> {
        if credential(&self.access, self.provider)? != self.credential {
            return Err(missing());
        }
        self.check_policy()
    }
}

impl Dialog {
    pub(in crate::desktop) fn for_turn(
        mut self,
        access: &CloudAccess,
        project: &Path,
    ) -> Result<Self, RunError> {
        let selection = access.selection.as_ref().ok_or_else(|| RunError {
            code: "original_model_unknown".into(),
        })?;
        if let Some(provider) = selection.provider()? {
            self.grant = Some(Arc::new(Grant {
                // An unanswered window must never keep a session lease alive.
                access: CloudAccess {
                    lease: None,
                    ..access.clone()
                },
                project: project.to_owned(),
                provider,
                revision: access
                    .grant_revision(project, provider)
                    .map_err(|_| denied())?,
                credential: credential(access, provider)?,
            }));
        }
        let key = access
            .redaction(selection)
            .redaction_key()
            .map_err(|_| missing())?;
        self.turn = Some(TurnReview {
            project: ievolve_store::redact::redact(&project.display().to_string(), &key),
            model: selection.model.clone(),
            plan: false,
        });
        Ok(self)
    }
}
