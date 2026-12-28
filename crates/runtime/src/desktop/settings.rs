//! Model settings, first-run checks and error notices.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ModelResult {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub failure: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ModelProfile {
    pub name: String,
    pub service: String,
    pub address: String,
    pub context: u32,
    pub tools: String,
    pub images: String,
    pub edits: String,
    pub reasoning: String,
    pub results: Vec<ModelResult>,
    pub advice: String,
    pub accuracy: f64,
    pub speed: f64,
    pub tested: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    pub show_hints: bool,
    pub keep_drafts: bool,
    pub check_tests: bool,
    pub check_formatting: bool,
    pub review_memory: bool,
    pub evaluate_packs: bool,
    pub notify_approval: bool,
    pub notify_completion: bool,
    pub notify_updates: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum PreferenceKey {
    ShowHints,
    KeepDrafts,
    CheckTests,
    CheckFormatting,
    ReviewMemory,
    EvaluatePacks,
    NotifyApproval,
    NotifyCompletion,
    NotifyUpdates,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SettingsData {
    pub project: String,
    pub version: String,
    pub models: Vec<ModelProfile>,
    pub current: String,
    pub preferences: Preferences,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum SettingsOperation {
    Preference { key: PreferenceKey, value: bool },
    Select { model: String },
    Retest { model: String },
    Address { model: String, address: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum SandboxExpectation {
    Block,
    Allow,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum SandboxOutcome {
    Blocked,
    Allowed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SandboxCheck {
    pub operation: String,
    pub target: String,
    pub expected: SandboxExpectation,
    pub outcome: SandboxOutcome,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SetupData {
    pub checks: Vec<SandboxCheck>,
    pub reason: String,
    pub read_only: bool,
    pub model: String,
    pub server: String,
    pub project: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub learning: Option<bool>,
    pub notice: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum SetupStep {
    #[serde(rename = "readonly")]
    ReadOnly,
    Start,
    Wsl,
    Retry,
    Update,
    Docker,
    Model,
    Project,
    Learn,
    Skip,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SetupOperation {
    pub op: SetupStep,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub scene: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum ErrorId {
    Model,
    Timeout,
    Isolation,
    Terminal,
    Conflict,
    Preview,
    Signature,
    Disk,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum ErrorTone {
    Bad,
    Ask,
    Warn,
    Term,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ErrorChoice {
    pub label: String,
    pub result: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ErrorNotice {
    pub id: ErrorId,
    pub title: String,
    pub place: String,
    pub tone: ErrorTone,
    pub what: String,
    pub now: String,
    pub actions: Vec<ErrorChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub result: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ErrorData(pub Vec<ErrorNotice>);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ErrorOperation {
    pub id: String,
    pub index: u32,
}
