use ievolve_core::{ModelError, ModelRequest};
use ievolve_model::openai::{Authorized, OpenAi, PriceTable, Report};
use ievolve_store::{
    consent::ConsentStore,
    credentials::{CredentialError, Credentials, SystemCredentials, read_key},
    redact::sanitize_request,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub(crate) const NAME: &str = "openai";

type Download = fn(&str, &mut dyn FnMut(&str) -> bool) -> (u16, Vec<u8>);

#[derive(Clone)]
pub struct CloudAccess {
    pub(crate) bundled_skills: &'static [(&'static str, &'static str)],
    pub(crate) selection: Option<crate::Selection>,
    pub(crate) folder: Option<PathBuf>,
    pub(crate) lease: Option<Arc<crate::control::Lease>>,
    pub(crate) consent: Arc<ConsentStore>,
    pub(crate) credentials: Arc<dyn Credentials>,
    pub(crate) web_download: Download,
    pub(crate) endpoint: String,
}

#[derive(Debug, thiserror::Error)]
pub enum AccessError {
    #[error(transparent)]
    Key(#[from] CredentialError),
    #[error(transparent)]
    Provider(#[from] ModelError),
    #[error("Cannot access project consent")]
    Consent,
}

impl CloudAccess {
    pub fn system() -> Result<Self, AccessError> {
        let home = std::env::home_dir()
            .ok_or(AccessError::Consent)?
            .join(".ievolve");
        Ok(Self {
            bundled_skills: crate::skills::BUNDLED,
            selection: None,
            folder: None,
            lease: None,
            consent: Arc::new(ConsentStore::new(home)),
            credentials: Arc::new(SystemCredentials),
            web_download: |url, authorized| ievolve_netproxy::fetch(url, authorized),
            endpoint: "https://api.openai.com".into(),
        })
    }

    pub fn set(&self, project: &Path, allow: bool) -> Result<(), AccessError> {
        self.consent
            .set(project, allow)
            .map_err(|_| AccessError::Consent)
    }

    /// The explicit import command validates only the key, without a project payload.
    pub async fn import(&self, path: &Path) -> Result<(), AccessError> {
        let key = read_key(path)?;
        let candidate = key.clone();
        let validator = OpenAi::new(
            &self.endpoint,
            move |request| {
                if request.is_some() {
                    return Err(ModelError::InvalidItem);
                }
                Ok(Authorized {
                    key: candidate.clone(),
                    request: None,
                })
            },
            PriceTable::default(),
            |_| {},
        )?;
        validator.list_models().await?;
        let credentials = self.credentials.clone();
        tokio::task::spawn_blocking(move || credentials.save(NAME, &key))
            .await
            .map_err(|_| CredentialError::Unavailable)??;
        Ok(())
    }

    pub fn provider(
        &self,
        project: PathBuf,
        prices: PriceTable,
        report: impl Fn(Report) + Send + Sync + 'static,
    ) -> Result<OpenAi, AccessError> {
        self.checked_provider(project, prices, |_| Ok(()), report)
    }

    pub(crate) fn check_consent(&self, project: &Path) -> bool {
        matches!(self.consent.allowed(project), Ok(true))
    }

    pub(crate) fn checked_provider(
        &self,
        project: PathBuf,
        prices: PriceTable,
        before: impl Fn(&ModelRequest) -> Result<(), ModelError> + Send + Sync + 'static,
        report: impl Fn(Report) + Send + Sync + 'static,
    ) -> Result<OpenAi, AccessError> {
        let project = project.canonicalize().map_err(|_| AccessError::Consent)?;
        let audit = self.model_audit(project.clone(), false);
        let consent = self.consent.clone();
        let vault = self.credentials.clone();
        Ok(OpenAi::new(
            &self.endpoint,
            move |original| {
                if !matches!(consent.allowed(&project), Ok(true)) {
                    return Err(ModelError::NeedsUser {
                        code: "project_consent_required".into(),
                    });
                }
                let key = vault.get(NAME).map_err(|_| ModelError::NeedsUser {
                    code: "credential_unavailable".into(),
                })?;
                let request = original
                    .as_ref()
                    .map(|r| sanitize_request(r, &key))
                    .transpose()?;
                if let Some(sanitized) = &request {
                    before(sanitized)?;
                }
                Ok(Authorized { key, request })
            },
            prices,
            report,
        )?
        .with_audit(audit))
    }
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
pub(crate) fn test_credentials() -> Arc<dyn Credentials> {
    Arc::new(tests::FakeStore::default())
}
