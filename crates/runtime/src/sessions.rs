//! Session lists for the command line. Reading one never claims a session.
use crate::{
    CloudAccess,
    desktop::{
        Activity,
        catalog::{self, CatalogSession},
    },
};
use ievolve_core::RunError;
use ievolve_store::{credentials::CredentialError, redact::redact};
use ievolve_supervisor::Session;
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

const TITLE: usize = 80;

/// One stored session, before its journal is read.
#[derive(Clone, Debug)]
pub struct StoredSession {
    pub project: PathBuf,
    pub id: String,
    pub created_at: i64,
    pub updated: SystemTime,
    pub activity: Activity,
}

/// How a conversation started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    Interface,
    /// A task that ran without the interface.
    Command,
    /// Another agent, by its short name.
    Agent(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    /// The start of the first message, with secrets masked.
    pub title: String,
    pub origin: Origin,
}

fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}

fn stored(project: &Path, session: CatalogSession) -> StoredSession {
    StoredSession {
        project: project.to_owned(),
        id: session.id,
        created_at: session.created_at,
        updated: session.journal_modified,
        activity: session.activity,
    }
}

impl CloudAccess {
    /// The sessions of a project, with the last used one first.
    pub fn stored_sessions(&self, project: &Path) -> Result<Vec<StoredSession>, RunError> {
        let project = project
            .canonicalize()
            .map_err(|_| error("project_missing"))?;
        let Some(root) = self
            .consent
            .existing_state_root(&project)
            .map_err(|_| error("session_failed"))?
        else {
            return Ok(vec![]);
        };
        let read = || catalog::retry(|| catalog::sessions(&root, self.lease.as_deref()));
        let sessions = match read() {
            Ok(sessions) => sessions,
            // A list never changes the database, so it cannot read one from an
            // earlier version. Opening the project once brings it up to date.
            Err(_) => {
                drop(self.project_store(&project)?);
                read().map_err(|_| error("session_failed"))?
            }
        };
        let mut sessions: Vec<_> = sessions.into_iter().map(|s| stored(&project, s)).collect();
        sessions.sort_by_key(|session| std::cmp::Reverse(session.updated));
        Ok(sessions)
    }

    /// Add the sessions of recent projects. A project that cannot be read
    /// must not hide the others.
    pub fn all_stored_sessions(&self, project: &Path) -> Result<Vec<StoredSession>, RunError> {
        let mut sessions = self.stored_sessions(project)?;
        let current = project
            .canonicalize()
            .map_err(|_| error("project_missing"))?;
        for entry in self
            .consent
            .recent_projects()
            .map_err(|_| error("project_catalog_unavailable"))?
        {
            if entry.path != current && self.recent_project(&entry.id).is_ok() {
                sessions.extend(self.stored_sessions(&entry.path).unwrap_or_default());
            }
        }
        sessions.sort_by_key(|session| std::cmp::Reverse(session.updated));
        Ok(sessions)
    }

    /// The key can be newer than a stored copy, so mask it again before the
    /// copy is shown.
    pub(crate) fn current_key(&self) -> Result<secrecy::SecretString, RunError> {
        match self.credentials.get(crate::access::NAME) {
            Ok(key) => Ok(key),
            Err(CredentialError::Missing) => Ok("".into()),
            Err(_) => Err(error("credential_unavailable")),
        }
    }

    /// Describe a conversation. Reviews, subagents and unused sessions have
    /// no message from the user, so they return nothing.
    pub fn session_summary(&self, session: &StoredSession) -> Result<Option<Summary>, RunError> {
        let root = self
            .consent
            .state_root(&session.project, false)
            .map_err(|_| error("session_missing"))?;
        let Some(headline) = Session::headline(&root, &*self.credentials, &session.id)? else {
            return Ok(None);
        };
        let key = self.current_key()?;
        Ok(Some(Summary {
            title: title(&redact(&headline.text, &key)),
            origin: match headline.agent {
                Some(agent) => Origin::Agent(agent),
                None if headline.command => Origin::Command,
                None => Origin::Interface,
            },
        }))
    }
}

/// Use the first line with text, on one line without control characters.
fn title(text: &str) -> String {
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
    let line = line
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    match line.char_indices().nth(TITLE) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::test_client as client;
    use ievolve_core::AgentEvent;
    use std::fs;

    type Test = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn a_title_is_one_masked_line() {
        assert_eq!(
            title("\n  Fix\tthe \u{1b}[31mcart\nand more"),
            "Fix the [31mcart"
        );
        assert_eq!(title(&"字".repeat(81)), format!("{}…", "字".repeat(80)));
        assert_eq!(title(" \n"), "");
    }

    #[test]
    fn lists_keep_projects_apart_and_skip_internal_sessions() -> Test {
        let dir = tempfile::tempdir()?;
        let (one, two) = (dir.path().join("one"), dir.path().join("two"));
        fs::create_dir(&one)?;
        fs::create_dir(&two)?;
        let access = client(dir.path());
        assert!(access.stored_sessions(&one)?.is_empty());
        let start = |project: &Path| -> Result<Session, Box<dyn std::error::Error>> {
            let root = access.consent.state_root(project, true)?;
            Ok(Session::open(&root, &*access.credentials, None)?)
        };
        let secret = format!("sk-{}", "x".repeat(24));
        start(&one)?.display_input(format!("Use {secret}"))?;
        start(&one)?.command_input("From a script".into())?;
        // A review records only its own notice.
        start(&one)?.record_event(&AgentEvent::Notice("Review session".into()))?;
        let busy = start(&two)?;
        let other = busy.id().to_owned();
        access.remember_project(&two)?;

        let sessions = access.stored_sessions(&one)?;
        assert_eq!(sessions.len(), 3);
        assert!(sessions.iter().all(|s| s.activity == Activity::Stopped));
        let mut found = sessions
            .iter()
            .filter_map(|s| access.session_summary(s).transpose())
            .collect::<Result<Vec<_>, _>>()?;
        found.sort_by(|a, b| a.title.cmp(&b.title));
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].title, "From a script");
        assert_eq!(found[0].origin, Origin::Command);
        assert_eq!(found[1].origin, Origin::Interface);
        assert!(found[1].title.starts_with("Use ") && !found[1].title.contains(&secret));

        let all = access.all_stored_sessions(&one)?;
        assert_eq!(all.len(), 4);
        let entry = all.iter().find(|s| s.id == other).ok_or("missing")?;
        assert_eq!(entry.project, two.canonicalize()?);
        assert_eq!(entry.activity, Activity::Terminal);
        Ok(())
    }
}
