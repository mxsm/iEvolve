use crate::NativeProvider;
use ievolve_core::{ModelError, ModelRequest};
use ievolve_model::openai::{Authorized, OpenAi, PriceTable, Report};
use ievolve_store::{
    consent::ConsentStore,
    credentials::{CredentialError, Credentials, SystemCredentials, read_key, read_key_from},
    redact::sanitize_request,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub(crate) const NAME: &str = NativeProvider::OpenAi.id();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CredentialStatus {
    pub available: bool,
    pub imported_at: Option<u64>,
}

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

/// Mask anything in a message that looks like an access token.
pub fn mask_tokens(text: &str) -> String {
    ievolve_store::redact::redact(text, &"".into())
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
    fn state_directory(
        base: Option<PathBuf>,
        profile: Option<PathBuf>,
    ) -> Result<PathBuf, AccessError> {
        let Some(path) = base else {
            return profile
                .map(|path| path.join(".ievolve"))
                .ok_or(AccessError::Consent);
        };
        if !path.is_absolute()
            || path
                .components()
                .any(|c| c == std::path::Component::ParentDir)
        {
            return Err(AccessError::Consent);
        }
        #[cfg(windows)]
        if !matches!(path.components().next(), Some(std::path::Component::Prefix(p))
            if matches!(p.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
        {
            return Err(AccessError::Consent);
        }
        Ok(path)
    }

    pub fn system() -> Result<Self, AccessError> {
        // Only the launching process can select a separate data directory.
        // An invalid selection must never select another profile implicitly.
        let home = Self::state_directory(
            std::env::var_os("IEVOLVE_HOME").map(PathBuf::from),
            std::env::home_dir(),
        )?;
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
        self.validate_import(path, None).await
    }

    /// Check a key from memory in the same way as one from a file.
    pub async fn import_from(&self, input: impl std::io::Read) -> Result<(), AccessError> {
        self.check_and_save(read_key_from(input)?, None).await
    }

    /// Forget the saved key. Project permissions stay as they are.
    pub fn remove_key(&self) -> Result<(), AccessError> {
        self.remove_provider_key(NativeProvider::OpenAi)
    }

    pub fn remove_provider_key(&self, provider: NativeProvider) -> Result<(), AccessError> {
        Ok(self.credentials.remove(provider.id())?)
    }

    /// Say whether a key is saved without returning it.
    pub fn has_key(&self) -> Result<bool, AccessError> {
        self.credential_status(NativeProvider::OpenAi)
            .map(|s| s.available)
    }

    pub fn credential_status(
        &self,
        provider: NativeProvider,
    ) -> Result<CredentialStatus, AccessError> {
        let available = match self.credentials.get(provider.id()) {
            Ok(_) => true,
            Err(CredentialError::Missing) => false,
            Err(error) => return Err(error.into()),
        };
        Ok(CredentialStatus {
            available,
            imported_at: if available {
                self.consent.imported_at(provider.id())
            } else {
                None
            },
        })
    }

    fn save_validated(
        &self,
        provider: NativeProvider,
        key: &secrecy::SecretString,
    ) -> Result<(), AccessError> {
        self.credentials.save(provider.id(), key)?;
        // Missing optional metadata must not turn a successful vault write into a failed import.
        let _ = self.consent.note_import(provider.id());
        Ok(())
    }

    pub(crate) async fn validate_import(
        &self,
        path: &Path,
        project: Option<PathBuf>,
    ) -> Result<(), AccessError> {
        self.check_and_save(read_key(path)?, project).await
    }

    async fn check_and_save(
        &self,
        key: secrecy::SecretString,
        project: Option<PathBuf>,
    ) -> Result<(), AccessError> {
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
        let validator = if let Some(project) = project {
            validator.with_audit(self.model_audit(project, Some(crate::NativeProvider::OpenAi)))
        } else {
            validator
        };
        validator.list_models().await?;
        let owner = self.clone();
        tokio::task::spawn_blocking(move || owner.save_validated(NativeProvider::OpenAi, &key))
            .await
            .map_err(|_| CredentialError::Unavailable)?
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
        let audit = self.model_audit(project.clone(), Some(crate::NativeProvider::OpenAi));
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
                let mask =
                    vault
                        .with_other_mask(NAME, &key)
                        .map_err(|_| ModelError::NeedsUser {
                            code: "credential_unavailable".into(),
                        })?;
                let request = original
                    .as_ref()
                    .map(|r| sanitize_request(r, &mask))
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
mod directories {
    use super::*;

    #[test]
    fn a_separate_data_directory_must_never_fall_back_to_the_regular_profile()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let profile = temp.path().join("regular");
        let isolated = temp.path().join("isolated");
        let select = |base| CloudAccess::state_directory(base, Some(profile.clone()));
        assert_eq!(select(None)?, profile.join(".ievolve"));
        assert_eq!(select(Some(isolated.clone()))?, isolated);
        assert!(select(Some(PathBuf::from("relative"))).is_err());
        assert!(select(Some(PathBuf::new())).is_err());
        assert!(select(Some(isolated.join("../other"))).is_err());
        assert!(!profile.exists());
        assert!(!isolated.exists());
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
pub(crate) fn test_credentials() -> Arc<dyn Credentials> {
    Arc::new(tests::FakeStore::default())
}
