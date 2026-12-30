//! Native setup is a projection of project grants and per-user credentials.
//! IPC selects a catalog entry and a reviewed revision. Only the host picks files.
use super::{
    ActionResult, Desktop, ExecutorId, GrantMode, ModelDetails, Sequence, Snapshot, StartupMode,
    client::{reason, refused},
    preferences::model_profiles,
};
use crate::{NativeProvider, Refusal};
use ievolve_store::redact::redact;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::atomic::Ordering};

type Result<T> = std::result::Result<T, Refusal>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum ConnectionOperation {
    Grant,
    Revoke,
    Import,
    Replace,
    Test,
    Remove,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectionChange {
    pub project: String,
    pub revision: String,
    pub provider: NativeProvider,
    pub op: ConnectionOperation,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompleteNativeSetup {
    pub project: String,
    pub revision: String,
    pub preferences: String,
    pub provider: NativeProvider,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct NativeReview {
    pub project: String,
    pub host: String,
    pub provider: NativeProvider,
    pub op: ConnectionOperation,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ProviderStatus {
    pub provider: NativeProvider,
    pub host: String,
    pub default_model: String,
    pub granted: bool,
    pub has_key: bool,
    pub imported_at: Option<String>,
    pub configured: bool,
    pub next: Option<ConnectionOperation>,
    pub operations: Vec<ConnectionOperation>,
    pub reason: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct NativeConnections {
    pub project: String,
    pub revision: String,
    pub providers: Vec<ProviderStatus>,
    pub profiles: Vec<ModelDetails>,
}

fn unavailable<T>(_: T) -> Refusal {
    refused("settings_unavailable")
}

impl Desktop {
    pub fn native_connections(&self, project: &str) -> Result<Snapshot<NativeConnections>> {
        use ConnectionOperation::*;
        let path = self.access.recent_project(project).map_err(reason)?;
        let (policy, stamp) = self
            .access
            .consent
            .with_policy(&path, |s, stamp| (s.clone(), stamp))
            .map_err(unavailable)?;
        let mut providers = Vec::new();
        for provider in NativeProvider::ALL {
            let granted = provider.permitted(&policy);
            let credential = self.access.credential_status(provider);
            let has_key = credential.as_ref().is_ok_and(|c| c.available);
            let mut operations = vec![if granted { Revoke } else { Grant }];
            if granted && credential.is_ok() {
                if has_key {
                    operations.extend([Test, Replace]);
                } else {
                    operations.push(Import);
                }
            }
            if has_key {
                operations.push(Remove);
            }
            let (next, reason) = if credential.is_err() {
                (None, Some("credential_unavailable".into()))
            } else if !granted {
                (Some(Grant), Some("project_consent_required".into()))
            } else if !has_key {
                (Some(Import), Some("credential_missing".into()))
            } else {
                (None, None)
            };
            providers.push(ProviderStatus {
                provider,
                host: provider.host().into(),
                default_model: provider.default_model().into(),
                granted,
                has_key,
                configured: granted && has_key,
                next,
                reason,
                operations,
                imported_at: credential
                    .ok()
                    .and_then(|c| c.imported_at)
                    .map(|n| n.to_string()),
            });
        }
        // Neither a key nor a digest derived from one crosses the webview boundary.
        let generation = self.tasks.key_generation.load(Ordering::Acquire);
        let revision = hex::encode(Sha256::digest(
            serde_json::to_vec(&(project, stamp, generation, &providers)).map_err(unavailable)?,
        ));
        Ok(Snapshot {
            seq: Sequence::try_from(0).map_err(refused)?,
            data: NativeConnections {
                project: project.into(),
                revision,
                providers,
                profiles: model_profiles(),
            },
        })
    }

    pub fn change_connection(
        &self,
        change: ConnectionChange,
        pick: impl FnOnce() -> Option<PathBuf>,
    ) -> Result<ActionResult> {
        use ConnectionOperation::*;
        let ConnectionChange {
            project,
            revision,
            provider,
            op,
        } = change;
        let path = self.access.recent_project(&project).map_err(reason)?;
        let view = self.native_connections(&project)?.data;
        let row = view
            .providers
            .iter()
            .find(|p| p.provider == provider)
            .ok_or_else(|| refused("unsupported_model"))?;
        if revision != view.revision || !row.operations.contains(&op) {
            return Ok(ActionResult::Stale);
        }
        let stale = || -> Result<bool> {
            Ok(self.native_connections(&project)?.data.revision != revision
                || self.access.recent_project(&project).map_err(reason)? != path)
        };
        // Revocation may interrupt a picker or a slow validation. It never waits
        // behind a vault write, a review prompt or an in-flight network request.
        let _writer = if matches!(op, Import | Replace | Remove) {
            Some(
                self.tasks
                    .key_writer
                    .try_lock()
                    .map_err(|_| refused("session_busy"))?,
            )
        } else {
            None
        };
        let observed = self.access.egress(&path).map_err(unavailable)?;
        if stale()? {
            return Ok(ActionResult::Stale);
        }
        if !matches!(op, Test | Revoke) {
            let _review = self.acquire_review(&project)?;
            let name = provider.label();
            let review = NativeReview {
                provider,
                op,
                host: provider.host().into(),
                project: redact(&path.display().to_string(), &self.knowledge_key()?),
            };
            let (question, body) = match op {
                Grant => (format!("Allow {name} for this project?"), provider.notice().to_owned()),
                Remove => (format!("Remove the {name} key?"),
                    "Remove the saved credential for all projects of this user. Project grants and history stay unchanged.".into()),
                Import | Replace => (format!("{} the {name} key?", if op == Replace { "Replace" } else { "Import" }),
                    format!("Choose a file in the system dialog. Validate the key with {} without project content. Only a valid key will be saved for all authorized projects of this user.", provider.host())),
                _ => return Err(refused("operation_unavailable")),
            };
            let details = format!("Project {}\n{body}", review.project);
            let dialog = self.tasks.prompts.dialog(
                &format!("knowledge-{project}"),
                name,
                crate::Control::default(),
                false,
            );
            if !dialog
                .review_with(
                    &question,
                    &details,
                    Some(super::prompts::ReviewScope::Connection(review)),
                )
                .map_err(reason)?
            {
                return Err(refused("approval_declined"));
            }
            if stale()? {
                return Ok(ActionResult::Stale);
            }
        }
        match op {
            Grant | Revoke => {
                let allow = op == Grant;
                self.access
                    .consent
                    .replace_settings(
                        &path,
                        &observed,
                        &provider.change(&observed, allow),
                        allow && provider == NativeProvider::OpenAi,
                    )
                    .map_err(|_| refused("permissions_unavailable"))?;
            }
            Remove => self
                .access
                .remove_provider_key(provider)
                .map_err(|e| e.connection_refusal(provider))?,
            Import | Replace | Test => {
                let file = if op == Test {
                    None
                } else {
                    Some(pick().ok_or_else(|| refused("approval_declined"))?)
                };
                if stale()? {
                    return Ok(ActionResult::Stale);
                }
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(unavailable)?;
                let result = match file {
                    Some(file) => {
                        runtime.block_on(self.access.import_provider_key(&path, provider, &file))
                    }
                    None => runtime.block_on(self.access.test_connection(&path, provider)),
                };
                result.map_err(|e| e.connection_refusal(provider))?;
            }
        }
        if _writer.is_some() {
            self.tasks.key_generation.fetch_add(1, Ordering::Release);
        }
        Ok(ActionResult::Done { session: None })
    }

    pub(super) fn complete_native_setup(
        &self,
        request: CompleteNativeSetup,
    ) -> Result<ActionResult> {
        let current = self.preferences()?.data;
        let view = self.native_connections(&request.project)?.data;
        if current.revision != request.preferences || view.revision != request.revision {
            return Ok(ActionResult::Stale);
        }
        let mut values = current.values;
        // Returning through settings must never change other projects' defaults implicitly.
        if matches!(
            values.startup,
            StartupMode::Checked | StartupMode::FileReview
        ) || !self.tray()?.data.is_empty()
        {
            return Err(refused("operation_unavailable"));
        }
        let provider = request.provider;
        let choice = provider
            .select(provider.default_model(), None)
            .map_err(reason)?;
        let path = self
            .access
            .recent_project(&request.project)
            .map_err(reason)?;
        self.access.check_native(&path, &choice).map_err(reason)?;
        values.startup = StartupMode::ReadOnly;
        values.mode = GrantMode::Read;
        values.executor = ExecutorId::Native;
        values.model = choice.model;
        values.effort = choice.effort;
        self.save_preferences(&request.preferences, values)
    }
}
