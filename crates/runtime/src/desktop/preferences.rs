//! Shared defaults are configuration. They cannot grant access or select a provider URL.
use super::{ExecutorId, GrantMode};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct UserPreferences {
    pub startup: super::StartupMode,
    pub update_project: Option<String>,
    pub model: String,
    pub effort: String,
    pub max_micros: Option<u32>,
    pub executor: ExecutorId,
    pub mode: GrantMode,
    pub modified_enter: bool,
    pub queue: bool,
    pub close_to_tray: bool,
    pub notify_approval: bool,
    pub notify_completion: bool,
    pub notify_failure: bool,
    pub theme: String,
    pub size: u8,
    pub reduce_motion: bool,
}

impl Default for UserPreferences {
    fn default() -> Self {
        let choice = crate::Selection::default();
        Self {
            startup: super::StartupMode::Initial,
            update_project: None,
            model: choice.model,
            effort: choice.effort,
            max_micros: None,
            executor: ExecutorId::Native,
            mode: GrantMode::Read,
            modified_enter: false,
            queue: false,
            close_to_tray: true,
            notify_approval: true,
            notify_completion: true,
            notify_failure: true,
            theme: "system".into(),
            size: 100,
            reduce_motion: false,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SharedPreferences {
    pub revision: String,
    pub values: UserPreferences,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ModelDetails {
    pub default_effort: String,
    pub name: String,
    pub context: String,
    pub tools: bool,
    pub images: bool,
    pub efforts: Vec<String>,
    pub destination: String,
    pub results: Option<String>,
}

pub(super) fn model_profiles() -> Vec<ModelDetails> {
    crate::DESKTOP_PROFILES
        .iter()
        .map(|p| ModelDetails {
            name: p.name.into(),
            default_effort: p.default_effort.into(),
            context: p.context.to_string(),
            tools: p.tools,
            images: p.images,
            efforts: p.efforts.iter().map(|v| v.to_string()).collect(),
            destination: p.destination().into(),
            // Published search_replace results for the ten example tasks, round two.
            results: match p.name {
                "gpt-6.3-astra" | "gpt-6.2-sol" => Some("18/20".into()),
                "gpt-6.1-terra" => Some("19/20".into()),
                _ => None,
            },
        })
        .collect()
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct UserData {
    pub directory: String,
    pub bytes: Option<String>,
    pub available: bool,
    pub imported_at: Option<String>,
    pub profiles: Vec<ModelDetails>,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ProjectSettings {
    pub revision: String,
    pub checks: Vec<String>,
    pub instructions: bool,
    pub folders: Vec<String>,
    pub folders_need_review: bool,
    pub recall: bool,
    pub learning: Option<bool>,
    pub allow_import: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum ProjectSetting {
    Recall { enabled: bool },
    Learning { enabled: bool },
    Folders { paths: Vec<String> },
    ImportKey {},
}

#[cfg(test)]
mod tests;

use super::{
    ActionResult, Desktop, Sequence, Snapshot,
    client::{reason, refused},
};
use crate::{CloudAccess, Refusal};
use ievolve_core::RunError;
use ievolve_store::redact::redact;
use sha2::{Digest, Sha256};
use std::path::PathBuf;

fn invalid() -> RunError {
    RunError {
        code: "invalid_preferences".into(),
    }
}
fn unavailable<T>(_: T) -> Refusal {
    refused("settings_unavailable")
}

impl UserPreferences {
    pub(crate) fn parse(bytes: Option<&[u8]>) -> Result<Self, RunError> {
        // Do not carry a previous container approval across the transition
        // to local execution. Preserve unrelated preferences on both systems.
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Saved {
            #[serde(flatten)]
            values: UserPreferences,
            #[serde(default, rename = "checked_with_mxc")]
            _legacy_check: Option<bool>,
        }
        let mut record: serde_json::Value =
            serde_json::from_slice(bytes.unwrap_or(b"{}")).map_err(|_| invalid())?;
        let legacy = record.get("startup").and_then(|v| v.as_str()) == Some("checked");
        if legacy {
            record["startup"] = "readOnly".into();
        }
        let mut values = serde_json::from_value::<Saved>(record)
            .map_err(|_| invalid())?
            .values;
        if legacy {
            values.mode = GrantMode::Read;
            values.executor = ExecutorId::Native;
        }
        values.validate()?;
        Ok(values)
    }

    fn validate(&self) -> Result<(), RunError> {
        self.selection()?;
        if self.startup == super::StartupMode::ReadOnly
            && (self.executor != ExecutorId::Native || !matches!(self.mode, GrantMode::Read))
            || (self.startup == super::StartupMode::FileReview
                && self.executor != ExecutorId::Native)
            || self.executor == ExecutorId::All
            || matches!(self.mode, GrantMode::Auto)
            || (self.executor != ExecutorId::Native && !matches!(self.mode, GrantMode::Each))
            || !matches!(self.theme.as_str(), "light" | "dark" | "system")
            || !matches!(self.size, 90 | 100 | 110 | 125)
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn selection(&self) -> Result<crate::Selection, RunError> {
        crate::select(&self.model, Some(&self.effort))
    }

    pub fn cap(&self, requested: u64) -> u64 {
        self.max_micros
            .map_or(requested, |n| requested.min(n.into()))
    }
}

impl CloudAccess {
    pub fn preferences(&self) -> Result<UserPreferences, RunError> {
        UserPreferences::parse(
            self.consent
                .preferences()
                .map_err(|_| invalid())?
                .as_deref(),
        )
    }
}

fn snapshot<T>(data: T) -> Result<Snapshot<T>, Refusal> {
    Ok(Snapshot {
        seq: Sequence::try_from(0).map_err(refused)?,
        data,
    })
}

fn version(bytes: Option<&[u8]>) -> String {
    hex::encode(Sha256::digest(bytes.unwrap_or_default()))
}

impl Desktop {
    /// Resolve once per command. A running task keeps its original options.
    pub fn configured(mut self) -> Result<Self, Refusal> {
        let prefs = self.access.preferences().map_err(reason)?;
        self.access = self.access.with_model(prefs.selection().map_err(reason)?);
        self.tasks.max_micros = prefs.max_micros;
        Ok(self)
    }

    pub fn preferences(&self) -> Result<Snapshot<SharedPreferences>, Refusal> {
        let bytes = self.access.consent.preferences().map_err(unavailable)?;
        snapshot(SharedPreferences {
            revision: version(bytes.as_deref()),
            values: UserPreferences::parse(bytes.as_deref()).map_err(reason)?,
        })
    }

    pub(super) fn configure(
        &self,
        revision: &str,
        values: UserPreferences,
    ) -> Result<ActionResult, Refusal> {
        let saved = self.preferences()?.data.values;
        if values.model != saved.model {
            crate::desktop_profile(&values.model).map_err(reason)?;
        }
        if saved.update_project != values.update_project {
            return Err(refused("update_blocked"));
        }
        if saved.startup != values.startup {
            return Err(refused("setup_read_only"));
        }
        self.save_preferences(revision, values)
    }

    pub(super) fn save_preferences(
        &self,
        revision: &str,
        values: UserPreferences,
    ) -> Result<ActionResult, Refusal> {
        values.validate().map_err(reason)?;
        let store = &self.access.consent;
        let current = store.preferences().map_err(unavailable)?;
        if version(current.as_deref()) != revision {
            return Ok(ActionResult::Stale);
        }
        let bytes = serde_json::to_vec_pretty(&values).map_err(unavailable)?;
        if !store
            .replace_preferences(current.as_deref(), &bytes)
            .map_err(unavailable)?
        {
            return Ok(ActionResult::Stale);
        }
        Ok(ActionResult::Done { session: None })
    }

    pub fn user_data(&self) -> Result<Snapshot<UserData>, Refusal> {
        let store = &self.access.consent;
        let status = self
            .access
            .credential_status(crate::NativeProvider::OpenAi)
            .map_err(|_| refused("credential_unavailable"))?;
        let directory = redact(
            &store.config_root().display().to_string(),
            &self.knowledge_key()?,
        );
        snapshot(UserData {
            directory,
            bytes: store.profile_bytes().map(|n| n.to_string()),
            available: status.available,
            imported_at: status.imported_at.map(|n| n.to_string()),
            profiles: model_profiles(),
        })
    }

    pub fn project_settings(&self, project: &str) -> Result<Snapshot<ProjectSettings>, Refusal> {
        let path = self.access.recent_project(project).map_err(reason)?;
        let key = self.knowledge_key()?;
        let store = if let Some(root) = self
            .access
            .consent
            .existing_state_root(&path)
            .map_err(unavailable)?
            && root.join("state.db").try_exists().map_err(unavailable)?
        {
            Some(self.access.project_store(&path).map_err(reason)?)
        } else {
            None
        };
        let checks = crate::verification::configured(&path, true, &[], &key)
            .map_err(reason)?
            .into_iter()
            .map(|c| c.requirement)
            .collect();
        let instructions = ievolve_tools::Project::open(&path)
            .map_err(reason)?
            .current("AGENTS.md")
            .map_err(unavailable)?
            .is_some();
        let record = self
            .access
            .consent
            .tool_record(&path)
            .map_err(unavailable)?;
        let folders_need_review = crate::ToolGrant::restore(record.clone()).is_err();
        let folders = record.folders().to_vec();
        if folders.iter().any(|p| redact(p, &key) != *p) {
            return Err(refused("settings_unavailable"));
        }
        #[cfg(feature = "learning")]
        let learning = Some(
            store
                .as_ref()
                .map(|s| s.queue_settings())
                .transpose()
                .map_err(unavailable)?
                .is_some_and(|s| s.enabled),
        );
        #[cfg(not(feature = "learning"))]
        let learning = None;
        let mut data = ProjectSettings {
            revision: String::new(),
            checks,
            instructions,
            folders,
            folders_need_review,
            recall: store
                .as_ref()
                .map(|s| s.recall_enabled())
                .transpose()
                .map_err(unavailable)?
                .unwrap_or(true),
            learning,
            allow_import: self.access.check_consent(&path),
        };
        data.revision = version(Some(
            &serde_json::to_vec(&(project, &data, &record)).map_err(unavailable)?,
        ));
        snapshot(data)
    }

    /// Only the host supplies the picker. No path or credential is accepted from IPC.
    pub fn change_setting(
        &self,
        project: &str,
        revision: &str,
        change: ProjectSetting,
        pick: impl FnOnce() -> Option<PathBuf>,
    ) -> Result<ActionResult, Refusal> {
        let path = self.access.recent_project(project).map_err(reason)?;
        let state = self.project_settings(project)?.data;
        if state.revision != revision {
            return Ok(ActionResult::Stale);
        }
        if matches!(change, ProjectSetting::ImportKey {}) {
            // The legacy OpenAI entry point uses the same host review, picker and write lock.
            if !state.allow_import {
                return Err(refused("project_consent_required"));
            }
            let provider = crate::NativeProvider::OpenAi;
            let view = self.native_connections(project)?.data;
            let op = if view
                .providers
                .iter()
                .any(|c| c.provider == provider && c.has_key)
            {
                super::ConnectionOperation::Replace
            } else {
                super::ConnectionOperation::Import
            };
            return self.change_connection(
                super::ConnectionChange {
                    project: project.into(),
                    revision: view.revision,
                    provider,
                    op,
                },
                pick,
            );
        }
        let _review = self.acquire_review(project)?;
        let mut proposed_tools = None;
        let details = match &change {
            ProjectSetting::Recall { .. } => None,
            ProjectSetting::Learning { .. } if state.learning.is_none() => {
                return Err(refused("operation_unavailable"));
            }
            ProjectSetting::Learning { enabled: true } => Some(
                "Enable background learning in this project. Practice can run programs automatically with your file and network access. Saved pack drafts retain their source evidence beyond 30 days. Evidence collection and cloud access stay unchanged.".into()
            ),
            ProjectSetting::Learning { .. } => None,
            ProjectSetting::Folders { paths } => {
                if paths.len() > 16 || paths.iter().any(|p| {
                    !std::path::Path::new(p).is_absolute() || p.len() > 1024 || p.chars().any(char::is_control)
                }) {
                    return Err(refused("invalid_preferences"));
                }
                proposed_tools = Some(crate::ToolGrant::prepare(paths)
                    .map_err(|_| refused("invalid_preferences"))?);
                Some(format!("Replace local tool folders for ALL projects with {paths:?}"))
            }
            ProjectSetting::ImportKey {} => return Err(refused("operation_unavailable")),
        };
        if let Some(details) = details {
            let message = format!("Project {path:?}\n{details}");
            if redact(&message, &self.knowledge_key()?) != message {
                return Err(refused("invalid_preferences"));
            }
            let dialog = self.tasks.prompts.dialog(
                &format!("knowledge-{project}"),
                "Settings",
                crate::Control::default(),
                false,
            );
            if !dialog
                .review("Apply these settings?", &message)
                .map_err(reason)?
            {
                return Err(refused("approval_declined"));
            }
            if self.project_settings(project)?.data.revision != revision {
                return Ok(ActionResult::Stale);
            }
        }
        match change {
            ProjectSetting::Recall { enabled } => {
                self.access
                    .memory_command(&path, if enabled { "/memory on" } else { "/memory off" })
                    .map_err(reason)?;
            }
            #[cfg(feature = "learning")]
            ProjectSetting::Learning { enabled } => {
                use crate::background::Control;
                self.access
                    .background(&path)
                    .map_err(unavailable)?
                    .control(if enabled {
                        Control::Enable
                    } else {
                        Control::Disable
                    })
                    .map_err(unavailable)?;
            }
            #[cfg(not(feature = "learning"))]
            ProjectSetting::Learning { .. } => return Err(refused("operation_unavailable")),
            ProjectSetting::Folders { .. } => self
                .access
                .approve_tool_folders(
                    &path,
                    &proposed_tools.ok_or_else(|| refused("invalid_preferences"))?,
                )
                .map_err(unavailable)?,
            ProjectSetting::ImportKey {} => return Err(refused("operation_unavailable")),
        }
        Ok(ActionResult::Done { session: None })
    }
}

#[cfg(test)]
#[test]
fn a_legacy_check_never_grants_local_execution() -> Result<(), RunError> {
    use super::StartupMode;
    for (before, after) in [
        ("readOnly", StartupMode::ReadOnly),
        ("initial", StartupMode::Initial),
        ("checked", StartupMode::ReadOnly),
    ] {
        let bytes = format!(r#"{{"startup":"{before}","theme":"dark"}}"#);
        let loaded = UserPreferences::parse(Some(bytes.as_bytes()))?;
        assert_eq!(loaded.startup, after);
        assert_eq!(loaded.theme, "dark");
    }
    let old = UserPreferences::parse(Some(
        br#"{"startup":"checked","mode":"each","checked_with_mxc":true}"#,
    ))?;
    assert_eq!(old.startup, StartupMode::ReadOnly);
    assert!(matches!(old.mode, GrantMode::Read));
    assert!(UserPreferences::parse(Some(br#"{"unknown":true}"#)).is_err());
    Ok(())
}
