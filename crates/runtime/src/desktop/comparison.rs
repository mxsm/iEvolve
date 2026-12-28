//! Information shown to the main window during a comparison.
use super::{ApprovalRequest, CheckOutcome, ExecutorChoice, ExecutorId, PreflightCriterion};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct ComparisonArgs {
    pub project: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ComparisonView {
    pub executors: Vec<ExecutorChoice>,
    pub criteria: Vec<PreflightCriterion>,
    pub revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub run: Option<ComparisonRun>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum ComparisonPhase {
    Running,
    Ready,
    Applying,
    Conflict,
    Applied,
    Insufficient,
    Stopped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ComparisonRun {
    pub id: String,
    pub goal: String,
    pub phase: ComparisonPhase,
    pub executors: Vec<ExecutorId>,
    pub criteria: Vec<PreflightCriterion>,
    pub results: Vec<ComparisonResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub prompt: Option<ApprovalRequest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub selected: Option<ExecutorId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ComparisonResult {
    pub who: ExecutorId,
    pub session: String,
    pub verdict: CheckOutcome,
    pub passed: u32,
    pub eligible: bool,
    pub changes: Vec<ComparisonChange>,
    pub requests: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub tokens: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ComparisonChange {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub before: Option<String>,
    pub after: String,
}
