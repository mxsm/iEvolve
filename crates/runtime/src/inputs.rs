//! Messages that the user sent before. They come from the session records, so
//! no other file holds them.
use crate::{CloudAccess, Submission};
use ievolve_core::{AgentEvent, RunError};
use ievolve_store::redact::redact;
use ievolve_supervisor::{Input, Session};
use secrecy::SecretString;
use std::path::Path;

/// Reading every session of a large project takes too long.
const SESSIONS: usize = 50;
const MESSAGES: usize = 500;

/// A message of one session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentMessage {
    /// The event that starts its work.
    pub sequence: u64,
    pub number: usize,
    /// Empty if the session did not keep the text.
    pub content: Submission,
    /// Undo can go back to the state before it.
    pub undoable: bool,
}

/// Treat text as pasted if the record does not say. Pasted text cannot run
/// commands or attach images.
fn masked(input: &Input, key: &SecretString) -> Submission {
    Submission {
        text: redact(&input.text, key),
        pasted: input.pasted.unwrap_or(true),
    }
}

impl CloudAccess {
    /// What the user typed in recent sessions of a project, with the oldest
    /// first. A session that cannot be read must not hide the others.
    pub fn earlier_messages(&self, project: &Path) -> Result<Vec<Submission>, RunError> {
        let sessions = self.stored_sessions(project)?;
        let key = self.current_key()?;
        let mut found = vec![];
        for session in sessions.iter().take(SESSIONS) {
            let Ok(root) = self.consent.state_root(&session.project, false) else {
                continue;
            };
            let inputs = Session::inputs(&root, &*self.credentials, &session.id);
            for input in inputs.unwrap_or_default().iter().rev() {
                found.push(masked(input, &key));
            }
            if found.len() >= MESSAGES {
                break;
            }
        }
        found.truncate(MESSAGES);
        found.reverse();
        Ok(found)
    }

    /// Mask a new message in the same way as the stored ones.
    pub fn masked_message(&self, text: &str) -> Result<String, RunError> {
        Ok(redact(text, &self.current_key()?))
    }

    /// The messages of a session in order. A number can appear again after an
    /// undo. Then only the last one counts.
    pub fn sent_messages(&self, project: &Path, id: &str) -> Result<Vec<SentMessage>, RunError> {
        let root = self
            .consent
            .state_root(project, false)
            .map_err(|_| RunError {
                code: "session_missing".into(),
            })?;
        let transcript = Session::transcript(&root, &*self.credentials, id)?;
        let key = self.current_key()?;
        let mut inputs = transcript.inputs.iter().peekable();
        let mut sent: Vec<SentMessage> = vec![];
        let mut last = None;
        for (sequence, event) in &transcript.events {
            while let Some((_, input)) = inputs.next_if(|(after, _)| after < sequence) {
                last = Some(input);
            }
            if let AgentEvent::Checkpoint { message } = event {
                for earlier in sent.iter_mut().filter(|m| m.number >= *message) {
                    earlier.undoable = false;
                }
                sent.push(SentMessage {
                    sequence: *sequence,
                    number: *message,
                    content: last.take().map_or_else(
                        || Submission {
                            text: String::new(),
                            pasted: true,
                        },
                        |input| masked(input, &key),
                    ),
                    undoable: transcript.undoable.contains(message),
                });
            }
        }
        Ok(sent)
    }
}

/// The files of a project for completion, without ignored ones. This can take
/// a few seconds in a large project.
pub fn project_files(project: &Path) -> Vec<String> {
    ievolve_tools::project_files(project).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::test_client as client;
    use std::fs;

    type Test = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn earlier_messages_are_masked_and_stay_in_their_project() -> Test {
        let dir = tempfile::tempdir()?;
        let (one, two) = (dir.path().join("one"), dir.path().join("two"));
        fs::create_dir(&one)?;
        fs::create_dir(&two)?;
        let access = client(dir.path());
        assert!(access.earlier_messages(&one)?.is_empty());
        let start = |project: &Path| -> Result<Session, Box<dyn std::error::Error>> {
            let root = access.consent.state_root(project, true)?;
            Ok(Session::open(&root, &*access.credentials, None)?)
        };
        let secret = format!("sk-{}", "x".repeat(24));
        let mut session = start(&one)?;
        session.typed_input("First\nline 第二行".into(), false)?;
        session.typed_input(format!("Use {secret}"), true)?;
        // An older record does not say how the text was entered.
        session.display_input("Old".into())?;
        start(&one)?.command_input("From a script".into())?;
        start(&two)?.typed_input("Elsewhere".into(), false)?;
        let found = access.earlier_messages(&one)?;
        let texts: Vec<_> = found.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(texts.len(), 3);
        assert_eq!((texts[0], texts[2]), ("First\nline 第二行", "Old"));
        assert!(texts[1].starts_with("Use ") && !texts[1].contains(&secret));
        let pasted: Vec<_> = found.iter().map(|m| m.pasted).collect();
        assert_eq!(pasted, [false, true, true]);
        assert!(!access.masked_message(&secret)?.contains(&secret));
        Ok(())
    }

    #[test]
    fn sent_messages_follow_undo_and_changes_from_elsewhere() -> Test {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("project");
        fs::create_dir(&project)?;
        let access = client(dir.path());
        let root = access.consent.state_root(&project, true)?;
        let mut session = Session::open(&root, &*access.credentials, None)?;
        let id = session.id().to_owned();
        let [a, b] = ["a", "b"].map(|s| s.repeat(40));
        let mut send = |text: &str, number: usize, before: &str, after: &str| -> Test {
            session.typed_input(text.into(), false)?;
            session.checkpoint(before)?;
            session.record_event(&AgentEvent::Checkpoint { message: number })?;
            session.snapshot_taken(after)?;
            Ok(())
        };
        send("one", 1, &a, &a)?;
        send("two", 2, &a, &b)?;
        let read = || -> Result<Vec<(usize, String, bool)>, RunError> {
            let sent = access.sent_messages(&project, &id)?;
            Ok(sent
                .into_iter()
                .map(|m| (m.number, m.content.text, m.undoable))
                .collect())
        };
        let entry = |n, text: &str, undoable| (n, text.to_owned(), undoable);
        assert_eq!(read()?, [entry(1, "one", true), entry(2, "two", true)]);
        session.rewind(2)?;
        session.record_event(&AgentEvent::Rewound { message: 2 })?;
        assert_eq!(read()?, [entry(1, "one", true), entry(2, "two", false)]);
        session.typed_input("again".into(), false)?;
        session.checkpoint(&a)?;
        session.record_event(&AgentEvent::Checkpoint { message: 2 })?;
        session.diverged()?;
        assert!(read()?.iter().all(|m| !m.2));
        assert_eq!(read()?[2].1, "again");
        Ok(())
    }
}
