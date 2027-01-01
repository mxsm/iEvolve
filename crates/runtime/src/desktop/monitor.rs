//! Desktop views of running tasks, delivered changes and compared results.
use super::{FileDiff, Status};
use serde::{Deserialize, Serialize};

mod journal;
pub(super) use journal::finished;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct RecordedTotals {
    pub unavailable: u32,
    pub completed: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct CheckEvidence {
    pub criterion: super::Criterion,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub receipt: Option<Receipt>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub output: String,
    pub finished: String,
    pub duration_ms: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DeliveryEvidence {
    pub id: String,
    pub checks: super::SessionChecks,
    pub criteria: Vec<CheckEvidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub verdict: Option<super::CheckOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub publication: Option<super::PublicationDetails>,
    pub files: Vec<super::FileSummary>,
    pub withheld: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum TrailKind {
    You,
    Mem,
    Write,
    Ok,
    Bad,
    Now,
    Ask,
    Idle,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TrailPoint {
    pub time: String,
    /// Position on the shared timeline from 0 to 50.
    pub x: f64,
    pub passed: u32,
    pub kind: TrailKind,
    pub title: String,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(
    test,
    derive(ts_rs::TS),
    ts(type = r#""/monitor/compare" | `/session/${string}`"#)
)]
pub struct MonitorRoute(String);

impl<'de> Deserialize<'de> for MonitorRoute {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

impl TryFrom<String> for MonitorRoute {
    type Error = &'static str;

    fn try_from(route: String) -> Result<Self, Self::Error> {
        // Match the session ID grammar in the desktop router.
        if route == "/monitor/compare"
            || route.strip_prefix("/session/").is_some_and(|id| {
                !id.is_empty()
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            })
        {
            Ok(Self(route))
        } else {
            Err("Invalid monitor route")
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum ReaderState {
    Running,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
    Stale,
    Unconfirmed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ReaderSummary {
    pub state: ReaderState,
    pub requests: u32,
    pub input: String,
    pub output: String,
    pub usd_micros: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct MonitorTask {
    /// Longest recorded run, excluding nested tool and model timings.
    #[serde(rename = "longestRunMs", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub longest_run_ms: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub when: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub readers: Option<Vec<ReaderSummary>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub caption: Option<String>,
    #[serde(rename = "canInterrupt", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub can_interrupt: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub verdict: Option<super::CheckOutcome>,
    pub id: String,
    pub name: String,
    pub who: String,
    pub route: MonitorRoute,
    pub status: Status,
    pub doing: String,
    pub used: String,
    pub total: u32,
    pub points: Vec<TrailPoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TimelineTick {
    pub label: String,
    pub x: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum SecurityMark {
    Shield,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(untagged)]
pub enum EventMark {
    Trail(TrailKind),
    Security(SecurityMark),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct MonitorEvent {
    pub time: String,
    pub mark: EventMark,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TokenShare {
    pub who: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub share: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub recorded: Option<RecordedTotals>,
    pub ticks: Vec<TimelineTick>,
    pub tasks: Vec<MonitorTask>,
    pub running: u32,
    pub waiting: u32,
    pub done_today: u32,
    pub blocked_today: u32,
    pub events: Vec<MonitorEvent>,
    pub tokens: Vec<TokenShare>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum ProofState {
    Ok,
    Bad,
    Ask,
    Now,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Proof {
    pub state: ProofState,
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct DeliveryItem {
    pub name: String,
    pub from: String,
    pub note: String,
    pub proof: Vec<Proof>,
    pub files: Vec<FileDiff>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum DeliveryDecision {
    Keep,
    Remove,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Delivery {
    pub name: String,
    pub summary: String,
    pub minutes: u32,
    pub items: Vec<DeliveryItem>,
    pub extra: FileDiff,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub decision: Option<DeliveryDecision>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub who: String,
    pub passed: u32,
    pub total: u32,
    pub approach: String,
    pub tradeoff: String,
    pub code: String,
    pub seconds: u32,
    pub memory_gb: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub extra: Option<String>,
    pub changed: String,
    pub cost: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub name: String,
    pub question: String,
    pub limit_seconds: u32,
    pub limit_gb: f64,
    pub candidates: Vec<Candidate>,
    pub same: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub selected: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::MonitorRoute;

    #[test]
    fn monitor_links_only_open_comparisons_and_session_ids() -> serde_json::Result<()> {
        for link in ["/monitor/compare", "/session/order_1-R"] {
            let route: MonitorRoute = serde_json::from_value(link.into())?;
            assert_eq!(serde_json::to_value(route)?, link);
        }
        for link in [
            "/monitor",
            "/session/",
            "/session/../order",
            "/session/id?scene=other",
        ] {
            assert!(serde_json::from_value::<MonitorRoute>(link.into()).is_err());
        }
        Ok(())
    }
}
