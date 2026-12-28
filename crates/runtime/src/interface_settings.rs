//! What the terminal interface needs before the first message, and what it keeps.
use crate::{CloudAccess, Level, Selection, desktop::UserPreferences};
use ievolve_core::RunError;
use serde_json::{Map, Value, json};
use std::path::Path;

/// What a message to a model needs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Readiness {
    /// An OpenAI key is saved. Nothing means that the credential store failed.
    pub key: Option<bool>,
    /// The user allowed this project to use OpenAI.
    pub allowed: bool,
}

fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}

fn object(bytes: Option<Vec<u8>>) -> Result<Map<String, Value>, RunError> {
    let Some(bytes) = bytes else {
        return Ok(Map::new());
    };
    serde_json::from_slice(&bytes).map_err(|_| error("invalid_preferences"))
}

impl CloudAccess {
    /// Look at the saved key and permission. This sends nothing.
    pub fn readiness(&self, project: &Path) -> Readiness {
        let level = self.egress(project).map(|settings| settings.level);
        Readiness {
            key: self.has_key().ok(),
            allowed: self.check_consent(project) || level.is_ok_and(|l| l == Level::Unrestricted),
        }
    }

    /// Use this model for new tasks. Other saved settings stay as they are.
    pub fn save_default_model(&self, selection: &Selection) -> Result<(), RunError> {
        let failed = |_| error("preferences_unavailable");
        let before = self.consent.preferences().map_err(failed)?;
        let mut values = object(before.clone())?;
        values.insert("model".into(), json!(selection.model));
        values.insert("effort".into(), json!(selection.effort));
        let bytes = serde_json::to_vec_pretty(&values).map_err(|_| error("invalid_preferences"))?;
        UserPreferences::parse(Some(&bytes))?;
        let saved = self
            .consent
            .replace_preferences(before.as_deref(), &bytes)
            .map_err(failed)?;
        saved
            .then_some(())
            .ok_or_else(|| error("preferences_changed"))
    }

    /// Whether the interface keeps the conversation in the history of the
    /// terminal. Nothing means that the user has not chosen yet.
    pub fn keeps_history(&self) -> Option<bool> {
        let saved = object(self.consent.terminal().ok()?).ok()?;
        saved.get("history")?.as_bool()
    }

    pub fn keep_history(&self, keep: bool) -> Result<(), RunError> {
        let failed = |_| error("preferences_unavailable");
        let before = self.consent.terminal().map_err(failed)?;
        // A damaged file holds nothing worth keeping.
        let mut values = object(before.clone()).unwrap_or_default();
        values.insert("history".into(), json!(keep));
        let bytes = serde_json::to_vec_pretty(&values).map_err(|_| error("invalid_preferences"))?;
        let saved = self
            .consent
            .replace_terminal(before.as_deref(), &bytes)
            .map_err(failed)?;
        saved
            .then_some(())
            .ok_or_else(|| error("preferences_changed"))
    }
}
