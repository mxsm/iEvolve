use super::Lease;
use crate::{
    ApprovalReply, CloudAccess, LineStats, Offer, Phase, Picture, SessionOptions, ToolUpdate, User,
};
use ievolve_core::{AgentEvent, RunError};
use std::{path::Path, sync::atomic::Ordering};

impl Lease {
    pub(crate) fn waiting_for(&self, controller: &Path) -> Option<bool> {
        (self.path == controller).then(|| self.prompts.load(Ordering::Relaxed) != 0)
    }

    fn prompt(&self) -> Waiting<'_> {
        self.prompts.fetch_add(1, Ordering::Relaxed);
        Waiting(self)
    }
}

// Concurrent prompts share the claim. No prompt text or answer enters the catalog.
struct Waiting<'a>(&'a Lease);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.prompts.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(crate) struct PromptUser<'a> {
    lease: &'a Lease,
    user: &'a dyn User,
}

impl CloudAccess {
    pub(crate) fn prompt_user<'a>(
        &'a self,
        project: &Path,
        options: &SessionOptions<'a>,
    ) -> Option<PromptUser<'a>> {
        let lease = self.lease.as_deref()?;
        let user = options.user?;
        if lease.path.file_stem()?.to_str()? != options.id? {
            return None;
        }
        let root = self.consent.state_root(project, false).ok()?;
        (lease.path.parent()? == root).then_some(PromptUser { lease, user })
    }
}

impl User for PromptUser<'_> {
    fn pictures(&self) -> &[Picture] {
        self.user.pictures()
    }

    fn interactive(&self) -> bool {
        self.user.interactive()
    }

    fn pasted(&self) -> bool {
        self.user.pasted()
    }

    fn phase(&self, phase: Phase) {
        self.user.phase(phase);
    }

    fn tool(&self, update: ToolUpdate) {
        self.user.tool(update);
    }

    fn wants_line_stats(&self) -> bool {
        self.user.wants_line_stats()
    }

    fn line_stats(&self, message: usize, stats: Vec<LineStats>) {
        self.user.line_stats(message, stats);
    }

    fn answer(&self, event: &AgentEvent) -> Result<Option<String>, RunError> {
        let _waiting = self.lease.prompt();
        self.user.answer(event)
    }

    fn approve(
        &self,
        event: &AgentEvent,
        offer: Offer<'_>,
    ) -> Result<Option<ApprovalReply>, RunError> {
        let _waiting = self.lease.prompt();
        self.user.approve(event, offer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ReplacementPreview;
    use std::fs::File;

    struct Dialog<'a>(&'a Lease);

    impl User for Dialog<'_> {
        fn interactive(&self) -> bool {
            assert_eq!(self.0.waiting_for(&self.0.path), Some(false));
            true
        }

        fn pasted(&self) -> bool {
            true
        }

        fn wants_line_stats(&self) -> bool {
            true
        }

        fn answer(&self, event: &AgentEvent) -> Result<Option<String>, RunError> {
            assert!(matches!(event, AgentEvent::Question { .. }));
            assert_eq!(self.0.waiting_for(&self.0.path), Some(true));
            assert_eq!(self.0.waiting_for(Path::new("other.controller")), None);
            Ok(Some("answer".into()))
        }

        fn approve(
            &self,
            event: &AgentEvent,
            offer: Offer<'_>,
        ) -> Result<Option<ApprovalReply>, RunError> {
            assert!(matches!(event, AgentEvent::ApprovalRequested { .. }));
            assert!(offer.preview.is_some_and(|p| p.after == "replacement"));
            assert_eq!(self.0.waiting_for(&self.0.path), Some(true));
            Err(RunError {
                code: "user_disconnected".into(),
            })
        }
    }

    #[test]
    fn overlapping_waits_end_with_the_last_reply() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("session.controller");
        let lease = Lease::new(path.clone(), File::create(&path)?);
        let first = lease.prompt();
        let second = lease.prompt();
        drop(first);
        assert_eq!(lease.waiting_for(&path), Some(true));
        drop(second);
        assert_eq!(lease.waiting_for(&path), Some(false));
        Ok(())
    }

    #[test]
    fn waiting_only_during_answers_and_cleared_on_failure() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("session.controller");
        let lease = Lease::new(path.clone(), File::create(&path)?);
        let user = PromptUser {
            lease: &lease,
            user: &Dialog(&lease),
        };
        assert!(user.interactive() && user.pasted() && user.wants_line_stats());
        assert_eq!(lease.waiting_for(&path), Some(false));
        let question = AgentEvent::Question {
            question: "Continue?".into(),
            options: vec![],
        };
        assert_eq!(user.answer(&question)?.as_deref(), Some("answer"));
        assert_eq!(lease.waiting_for(&path), Some(false));
        let approval = AgentEvent::ApprovalRequested {
            request: "Replace?".into(),
            effects: vec![],
        };
        let preview = ReplacementPreview {
            path: "file".into(),
            before: None,
            after: "replacement".into(),
        };
        let offer = Offer {
            preview: Some(&preview),
            session: false,
            file_only: false,
        };
        assert!(matches!(user.approve(&approval, offer), Err(e) if e.code == "user_disconnected"));
        assert_eq!(lease.waiting_for(&path), Some(false));
        Ok(())
    }
}
