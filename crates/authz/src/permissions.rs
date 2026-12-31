use super::{Decision, Evaluation};
use ievolve_core::Effect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionMode {
    ReadOnly,
    Ask,
    Auto,
}

/// Project and tool validation can further restrict command availability.
/// Planning suppresses publication and direct network tools.
pub fn decide(
    mode: PermissionMode,
    plan: bool,
    commands_enabled: bool,
    evaluation: &Evaluation<'_>,
) -> Decision {
    let action = match mode {
        PermissionMode::ReadOnly => Decision::Deny,
        _ if !commands_enabled => Decision::Deny,
        PermissionMode::Ask => Decision::Ask,
        PermissionMode::Auto => Decision::Allow,
    };
    evaluation
        .effects
        .iter()
        .map(|effect| match effect {
            Effect::Read(_) => Decision::Allow,
            Effect::Write(_) | Effect::Connect { .. } if plan => Decision::Deny,
            Effect::Write(_) | Effect::Connect { .. } => action,
            Effect::Execute { .. } | Effect::Unknown if evaluation.command_policy.is_some() => {
                action
            }
            Effect::Execute { .. } | Effect::Unknown => Decision::Deny,
        })
        .max()
        .unwrap_or(Decision::Deny)
        .max(evaluation.decision)
}

/// A controller can review one built-in text replacement without running
/// a command. Never apply this decision to the outputs of a command or a batch.
/// The caller must show the exact before and after bytes for this one write.
pub fn reviewed_edit(mode: PermissionMode, plan: bool, evaluation: &Evaluation<'_>) -> Decision {
    if mode == PermissionMode::Ask
        && !plan
        && matches!(evaluation.effects.as_slice(), [Effect::Write(_)])
        && evaluation.command_policy.is_none()
    {
        Decision::Ask.max(evaluation.decision)
    } else {
        Decision::Deny
    }
}

/// A single-use record of what was shown. Deliberately neither cloneable nor
/// printable. The caller must still re-evaluate policy before dispatch.
///
/// ```compile_fail,E0382
/// use ievolve_authz::Approval;
/// let approved = Approval::new("plan", &[], b"inspect");
/// assert!(approved.matches("plan", &[], b"inspect"));
/// assert!(approved.matches("plan", &[], b"inspect"));
/// ```
pub struct Approval {
    description: String,
    effects: Vec<Effect>,
    content: Vec<u8>,
}

impl Approval {
    pub fn new(description: &str, effects: &[Effect], content: &[u8]) -> Self {
        Self {
            description: description.into(),
            effects: effects.to_vec(),
            content: content.to_vec(),
        }
    }

    /// Consume the approval on the first comparison, including a mismatch.
    #[must_use]
    pub fn matches(self, description: &str, effects: &[Effect], content: &[u8]) -> bool {
        self.description == description
            && self.content == content
            && self.effects.len() == effects.len()
            && self.effects.iter().zip(effects).all(|(a, b)| match (a, b) {
                // Path equality ignores some changes to spelling. The approval
                // must bind the exact paths submitted for confirmation.
                (Effect::Read(x), Effect::Read(y)) | (Effect::Write(x), Effect::Write(y)) => {
                    x.as_os_str() == y.as_os_str()
                }
                _ => a == b,
            })
    }
}
