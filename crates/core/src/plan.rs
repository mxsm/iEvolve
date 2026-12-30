//! Plan data carries no execution or approval authority.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Pending,
    InProgress,
    AwaitingVerification,
    Reported,
    /// Only the host can project this state from a matching check receipt.
    Verified,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanStep {
    pub id: String,
    pub title: String,
    pub state: StepState,
    pub requirement_ids: Vec<String>,
    pub references: Vec<String>,
}

impl PlanStep {
    pub fn display(&self) -> String {
        let state = match self.state {
            StepState::Pending => "pending",
            StepState::InProgress => "in progress",
            StepState::AwaitingVerification => "awaiting verification",
            StepState::Reported => "reported",
            StepState::Verified => "verified",
        };
        let mut text = format!("[{}] {} · {state}", self.id, self.title);
        if !self.requirement_ids.is_empty() {
            text.push_str(&format!(" ({})", self.requirement_ids.join(", ")));
        }
        if !self.references.is_empty() {
            text.push_str(&format!(" · {}", self.references.join(", ")));
        }
        text
    }
}

/// The revision covers the entire ordered list. For a tool request it is
/// the last revision seen, for a committed event it is the revision assigned.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanRevision {
    pub revision: u64,
    pub steps: Vec<PlanStep>,
}

impl PlanRevision {
    pub fn lines(&self) -> Vec<String> {
        std::iter::once(format!("Plan revision {}", self.revision))
            .chain(self.steps.iter().map(PlanStep::display))
            .collect()
    }

    pub fn valid_update(&self) -> bool {
        let text = |s: &str| {
            !s.trim().is_empty()
                && s.len() <= 256
                && !s.chars().any(|c| {
                    c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                })
        };
        (1..=16).contains(&self.steps.len())
            && self.steps.iter().all(|step| {
                text(&step.title)
                    && step.id.len() <= 64
                    && step.requirement_ids.len() <= 64
                    && step.references.len() <= 4
                    && step.references.iter().all(|r| text(r))
                    && match step.state {
                        StepState::Verified => false,
                        StepState::Reported => {
                            step.requirement_ids.is_empty() && !step.references.is_empty()
                        }
                        StepState::AwaitingVerification => !step.requirement_ids.is_empty(),
                        StepState::Pending | StepState::InProgress => true,
                    }
            })
    }
}
