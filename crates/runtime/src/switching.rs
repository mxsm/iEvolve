//! Provider choice is explicit. A resumed session defaults to its current segment.
use crate::{CloudAccess, PermissionMode, Selection, select};
use ievolve_core::{AgentEvent, ModelError, ModelRequest, RunError};
use ievolve_model::openai::{local_body, response_body};
use ievolve_store::credentials::{CredentialError, Credentials};
use ievolve_supervisor::Session;
use secrecy::SecretString;
use std::{path::Path, sync::Arc};

fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}

pub(crate) fn wire_body(request: &ModelRequest) -> Result<Vec<u8>, ModelError> {
    if request.model == crate::LOCAL_MODEL {
        local_body(request)
    } else if request.model.starts_with("deepseek-") {
        ievolve_model::openai::deepseek::body(request)
    } else {
        response_body(request)
    }
}

// Only used by local redactors. An empty extra pattern leaves token masking
// enabled without ever looking up or passing a cloud credential to Ollama.
struct TokenPatterns;

impl Credentials for TokenPatterns {
    fn get(&self, name: &str) -> Result<SecretString, CredentialError> {
        if name == crate::access::NAME {
            Ok("".into())
        } else {
            Err(CredentialError::Missing)
        }
    }
    fn save(&self, _: &str, _: &SecretString) -> Result<(), CredentialError> {
        Err(CredentialError::Unavailable)
    }
}

/// A route is derived from the model used by this turn, never the current preference.
pub(crate) enum Route {
    Local(SecretString),
    Native(crate::NativeProvider),
}

impl Route {
    pub(crate) fn new(selection: &Selection, mask: &SecretString) -> Result<Self, RunError> {
        Ok(match selection.provider()? {
            Some(provider) => Self::Native(provider),
            None => Self::Local(mask.clone()),
        })
    }
}

pub(crate) fn restore(saved: Option<(String, String)>) -> Result<Selection, RunError> {
    let (model, effort) = saved.ok_or_else(|| error("original_model_unknown"))?;
    select(&model, Some(&effort)).map_err(|_| error("original_model_unknown"))
}

pub(crate) fn same_destination(previous: &Selection, next: &Selection) -> Result<(), RunError> {
    // Retain the explicit CLI transfer to local inference. DeepSeek has no
    // permission to receive a prior segment, including a local summary.
    if previous.deepseek() != next.deepseek() {
        return Err(error("new_session_required"));
    }
    Ok(())
}

impl CloudAccess {
    pub fn with_model(mut self, selection: Selection) -> Self {
        self.selection = Some(selection);
        self
    }

    pub fn session_model(&self, project: &Path, id: &str) -> Result<Selection, RunError> {
        let root = self
            .consent
            .state_root(project, false)
            .map_err(|_| error("session_missing"))?;
        restore(Session::selected(&root, &*self.credentials, id)?)
    }

    pub(crate) fn authorize_model(
        &self,
        project: &Path,
        selection: &Selection,
    ) -> Result<(), RunError> {
        if let Some(provider) = selection.provider()?
            && !self.permits_provider(project, provider)
            && !self
                .egress(project)
                .is_ok_and(|s| s.level == crate::Level::Unrestricted)
        {
            return Err(error("project_consent_required"));
        }
        Ok(())
    }

    pub(crate) fn check_native(
        &self,
        project: &Path,
        selection: &Selection,
    ) -> Result<(), RunError> {
        if let Some(provider) = selection.provider()? {
            if !self.permits_provider(project, provider) {
                return Err(error("project_consent_required"));
            }
            self.credentials
                .get(provider.id())
                .map_err(|_| error("credential_unavailable"))?;
        }
        Ok(())
    }

    pub(crate) fn redaction(&self, selection: &Selection) -> Arc<dyn Credentials> {
        if selection.local() {
            Arc::new(TokenPatterns)
        } else {
            self.credentials.clone()
        }
    }

    pub fn switch_model(
        &mut self,
        project: &Path,
        id: Option<&str>,
        selection: Selection,
        mode: PermissionMode,
    ) -> Result<Option<String>, RunError> {
        self.authorize_model(project, &selection)?;
        let mut result = None;
        if let Some(id) = id {
            let state = self
                .consent
                .state_root(project, false)
                .map_err(|_| error("session_missing"))?;
            let _lease = self.control_for(&state, id)?;
            let mut session = Session::open(&state, &*self.credentials, Some(id))?;
            same_destination(&restore(session.current_selection())?, &selection)?;
            if let Some(summary) = transition(&mut session, &selection, mode)? {
                session.record_event(&AgentEvent::Compacted {
                    summary: summary.clone(),
                })?;
                result = Some(summary);
            }
        }
        self.selection = Some(selection);
        Ok(result)
    }
}

pub(crate) fn transition(
    session: &mut Session,
    selection: &Selection,
    mode: PermissionMode,
) -> Result<Option<String>, RunError> {
    let Some(prior) = session.history()? else {
        session.select_model(&selection.model, &selection.effort)?;
        return Ok(None);
    };
    let previous = restore(Some((prior.model.clone(), prior.effort.clone())))?;
    same_destination(&previous, selection)?;
    if !crate::profile(&selection.model)?.images
        && prior.items.iter().any(crate::pictures::has_image)
    {
        return Err(crate::pictures::unsupported());
    }
    if prior.model == selection.model && prior.effort == selection.effort {
        session.select_model(&selection.model, &selection.effort)?;
        return Ok(None);
    }
    let carry = crate::context::carry(session, mode, vec![]);
    let (mut next, summary) =
        ievolve_kernel::context::compact(ievolve_model::encode, &prior, &carry)?;
    next.model.clone_from(&selection.model);
    next.effort.clone_from(&selection.effort);
    session.start_segment(&next, &summary)?;
    Ok(Some(summary))
}
