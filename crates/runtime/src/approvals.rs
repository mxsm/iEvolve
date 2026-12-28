//! What a person answered about one displayed action, and what that covers later.

use crate::{PermissionMode, ReplacementPreview};
use ievolve_core::Effect;
use std::sync::{Arc, Mutex};

/// A decision about one displayed action. Answers to model questions are text
/// and can never become one of these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApprovalReply {
    /// Allow only the displayed action.
    Once,
    /// Also allow identical commands, or later edits of this file, until the
    /// session is resumed or its permissions change.
    Session,
    /// Decline this action and continue the task. The reason is optional.
    Refuse(Option<String>),
    /// Decline this action and stop the task.
    Stop,
}

impl ApprovalReply {
    /// Read an answer typed at a terminal prompt. Only the exact word allows.
    pub fn typed(text: &str) -> Self {
        match text.strip_prefix("no ").map(str::trim) {
            _ if text == "yes" => Self::Once,
            Some(reason) if !reason.is_empty() => Self::Refuse(Some(reason.into())),
            _ => Self::Refuse(None),
        }
    }

    pub fn allows(&self) -> bool {
        matches!(self, Self::Once | Self::Session)
    }
}

/// What the person sees and can choose besides the request itself.
#[derive(Clone, Copy, Default)]
pub struct Offer<'a> {
    /// The exact old and new text of a file change.
    pub preview: Option<&'a ReplacementPreview>,
    /// Whether [`ApprovalReply::Session`] is available. Otherwise it counts
    /// as [`ApprovalReply::Once`].
    pub session: bool,
}

/// One action, compared character by character.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Command {
        name: String,
        /// The unparsed arguments, including the directory.
        arguments: String,
        scope: String,
        effects: Vec<Effect>,
    },
    Edit {
        path: String,
    },
    /// One proposed content of a file.
    Content {
        path: String,
        after: Vec<u8>,
    },
}

type Scope = (String, PermissionMode, bool);

#[derive(Default)]
struct State {
    scope: Option<Scope>,
    allowed: Vec<Action>,
    declined: Vec<Action>,
}

/// Approvals that last for a session. They exist only in memory. A client keeps
/// one value while it stays on a session and drops it to forget everything.
#[derive(Clone, Default)]
pub struct SessionApprovals(Arc<Mutex<State>>);

impl SessionApprovals {
    /// Start a message. Another session, permission mode or plan state clears
    /// what was allowed. A declined action can be proposed again.
    pub(crate) fn begin(&self, session: &str, mode: PermissionMode, plan: bool) {
        self.edit(|state| {
            let scope = Some((session.to_owned(), mode, plan));
            if state.scope != scope {
                state.allowed.clear();
                state.scope = scope;
            }
            state.declined.clear();
        });
    }

    pub(crate) fn allow(&self, action: Action) {
        self.edit(|state| state.allowed.push(action));
    }

    pub(crate) fn allows(&self, action: &Action) -> bool {
        self.edit(|state| state.allowed.contains(action))
            .unwrap_or(false)
    }

    /// After a refusal nothing stays allowed for the session.
    pub(crate) fn decline(&self, action: Action) {
        self.edit(|state| {
            state.allowed.clear();
            state.declined.push(action);
        });
    }

    pub(crate) fn declined(&self, action: &Action) -> bool {
        // Without the record, treat the action as declined.
        self.edit(|state| state.declined.contains(action))
            .unwrap_or(true)
    }

    pub(crate) fn clear(&self) {
        self.edit(|state| state.allowed.clear());
    }

    fn edit<T>(&self, change: impl FnOnce(&mut State) -> T) -> Option<T> {
        self.0.lock().ok().map(|mut state| change(&mut state))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_word_allows() {
        assert_eq!(ApprovalReply::typed("yes"), ApprovalReply::Once);
        for text in ["", "no", "no ", "YES", " yes", "yes ", "y", "yes please"] {
            assert_eq!(ApprovalReply::typed(text), ApprovalReply::Refuse(None));
        }
        assert_eq!(
            ApprovalReply::typed("no keep the file"),
            ApprovalReply::Refuse(Some("keep the file".into()))
        );
    }

    #[test]
    fn another_session_mode_or_plan_forgets_what_was_allowed() {
        let edit = Action::Edit {
            path: "cart.js".into(),
        };
        for (session, mode, plan, kept) in [
            ("a", PermissionMode::Ask, false, true),
            ("b", PermissionMode::Ask, false, false),
            ("a", PermissionMode::Auto, false, false),
            ("a", PermissionMode::Ask, true, false),
        ] {
            let approvals = SessionApprovals::default();
            approvals.begin("a", PermissionMode::Ask, false);
            approvals.allow(edit.clone());
            assert!(approvals.allows(&edit));
            approvals.begin(session, mode, plan);
            assert_eq!(approvals.allows(&edit), kept);
        }
    }

    #[test]
    fn a_refusal_clears_the_rest_and_lasts_for_one_message() {
        let action = |arguments: &str| Action::Command {
            name: "shell".into(),
            arguments: arguments.into(),
            scope: String::new(),
            effects: vec![Effect::Unknown],
        };
        let approvals = SessionApprovals::default();
        approvals.begin("a", PermissionMode::Ask, false);
        approvals.allow(action("npm test"));
        assert!(!approvals.allows(&action("npm  test")));
        approvals.decline(action("rm cart.js"));
        assert!(!approvals.allows(&action("npm test")));
        assert!(approvals.declined(&action("rm cart.js")));
        assert!(!approvals.declined(&action("rm other.js")));
        approvals.begin("a", PermissionMode::Ask, false);
        assert!(!approvals.declined(&action("rm cart.js")));
    }
}
