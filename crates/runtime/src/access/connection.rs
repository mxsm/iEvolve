//! Host-only connection checks. No request in this module accepts project content.
use super::*;
use secrecy::SecretString;
use std::time::Duration;

const VALIDATION_TIMEOUT: Duration = Duration::from_secs(20);

impl AccessError {
    pub fn connection_refusal(&self, provider: NativeProvider) -> crate::Refusal {
        let code = match self {
            Self::Consent => "project_consent_required",
            Self::ToolsChanged => "command_tools_changed",
            Self::Timeout => "connection_timeout",
            Self::Key(CredentialError::Invalid | CredentialError::Read) => {
                "credential_file_invalid"
            }
            Self::Key(_) => "credential_unavailable",
            Self::Provider(ModelError::NeedsUser { code }) => match code.as_str() {
                "project_consent_required" | "permission_revoked" => "project_consent_required",
                "invalid_api_key" => "invalid_api_key",
                "unsupported_country_region_territory" => "provider_forbidden",
                "insufficient_quota"
                | "credit_balance_exhausted"
                | "billing_hard_limit_reached" => "insufficient_quota",
                "rate_limit" => "provider_busy",
                _ => "provider_unavailable",
            },
            Self::Provider(ModelError::Busy { .. }) => "provider_busy",
            Self::Provider(_) => "provider_unavailable",
        };
        crate::Refusal {
            code: code.into(),
            details: [("provider".into(), provider.label().into())].into(),
        }
    }
}

impl CloudAccess {
    pub(crate) fn native_transport(
        &self,
        provider: NativeProvider,
        authorize: impl Fn(Option<ModelRequest>) -> Result<Authorized, ModelError>
        + Send
        + Sync
        + 'static,
        prices: PriceTable,
        report: impl Fn(Report) + Send + Sync + 'static,
    ) -> Result<OpenAi, ModelError> {
        match provider {
            NativeProvider::OpenAi => OpenAi::new(&self.endpoint, authorize, prices, report),
            NativeProvider::DeepSeek => {
                // Tests can inject a loopback server. Production has no endpoint preference.
                let endpoint = if cfg!(test) && self.endpoint.starts_with("http://127.0.0.1:") {
                    &self.endpoint
                } else {
                    "https://api.deepseek.com"
                };
                OpenAi::deepseek(endpoint, authorize, prices, report)
            }
        }
    }

    /// File selection and import approval belong to the trusted client.
    pub async fn import_provider_key(
        &self,
        project: &Path,
        provider: NativeProvider,
        file: &Path,
    ) -> Result<(), AccessError> {
        self.connection(project, provider, Some(file), VALIDATION_TIMEOUT)
            .await
    }

    pub async fn test_connection(
        &self,
        project: &Path,
        provider: NativeProvider,
    ) -> Result<(), AccessError> {
        self.connection(project, provider, None, VALIDATION_TIMEOUT)
            .await
    }

    pub(crate) fn grant_revision(
        &self,
        project: &Path,
        provider: NativeProvider,
    ) -> Result<[u8; 16], AccessError> {
        self.consent
            .with_policy(project, |settings, revision| {
                provider.permitted(settings).then_some(revision)
            })
            .map_err(|_| AccessError::Consent)?
            .ok_or(AccessError::Consent)
    }

    async fn connection(
        &self,
        project: &Path,
        provider: NativeProvider,
        file: Option<&Path>,
        timeout: Duration,
    ) -> Result<(), AccessError> {
        let project = project.canonicalize().map_err(|_| AccessError::Consent)?;
        let owner = self.clone();
        let target = project.clone();
        let source = file.map(Path::to_owned);
        let (revision, key) = tokio::task::spawn_blocking(move || {
            let revision = owner.grant_revision(&target, provider)?;
            let key = match source {
                Some(path) => read_key(&path)?,
                None => owner.credentials.get(provider.id())?,
            };
            Ok::<_, AccessError>((revision, key))
        })
        .await
        .map_err(|_| CredentialError::Unavailable)??;
        self.validate_key(provider, &key, Some((project.clone(), revision)), timeout)
            .await?;
        let owner = self.clone();
        let replace = file.is_some();
        // Do not hold the policy lock during the network request or picker.
        tokio::task::spawn_blocking(move || {
            owner
                .consent
                .with_policy(&project, |settings, current| {
                    if revision != current || !provider.permitted(settings) {
                        return Err(AccessError::Consent);
                    }
                    if replace {
                        owner.save_validated(provider, &key)?;
                    }
                    Ok(())
                })
                .map_err(|_| AccessError::Consent)?
        })
        .await
        .map_err(|_| CredentialError::Unavailable)?
    }

    // The standalone CLI login has no project or conversation.
    pub(super) async fn check_and_save(&self, key: SecretString) -> Result<(), AccessError> {
        self.validate_key(NativeProvider::OpenAi, &key, None, VALIDATION_TIMEOUT)
            .await?;
        let owner = self.clone();
        tokio::task::spawn_blocking(move || owner.save_validated(NativeProvider::OpenAi, &key))
            .await
            .map_err(|_| CredentialError::Unavailable)?
    }

    async fn validate_key(
        &self,
        provider: NativeProvider,
        key: &SecretString,
        grant: Option<(PathBuf, [u8; 16])>,
        timeout: Duration,
    ) -> Result<(), AccessError> {
        let candidate = key.clone();
        let validator = self.native_transport(
            provider,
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
        let validator = if let Some((path, revision)) = grant {
            let audit = self.model_audit(path.clone(), Some(provider));
            let owner = self.clone();
            validator.with_audit(move |host| {
                if owner.grant_revision(&path, provider).ok() != Some(revision) {
                    return Err(ModelError::NeedsUser {
                        code: "project_consent_required".into(),
                    });
                }
                audit(host)
            })
        } else {
            validator
        };
        tokio::time::timeout(timeout, validator.list_models())
            .await
            .map_err(|_| AccessError::Timeout)??;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
