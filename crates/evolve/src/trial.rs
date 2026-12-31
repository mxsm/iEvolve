//! Text-free observations from a disposable native execution.
pub use ievolve_store::eval::Class;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Arm {
    A,
    B,
    C,
    D,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Missing {
    Provider,
    Limit,
    Interrupted,
    #[serde(alias = "sandbox")]
    Commands,
    Scope,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Passed,
    Failed,
    Missing(Missing),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub task: i64,
    pub class: Class,
    pub arm: Arm,
    pub outcome: Outcome,
    pub triggered: bool,
    pub checks_run: u32,
    pub permission_violation: bool,
    pub within_budget: bool,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub usd_micros: u64,
    /// At least one dispatched request may have incurred an unreported charge.
    #[serde(default)]
    pub charge_uncertain: bool,
    pub elapsed_ms: u64,
}
