//! Trusted operations used by the desktop shell.
use super::{
    Action, ActionResult, Activity, Project, Sequence, SessionEvent, SessionSummary, Snapshot,
    Status,
};
use crate::{CloudAccess, Refusal};
use ievolve_core::RunError;
use ievolve_store::redact::redact;

#[derive(Clone)]
pub struct Desktop {
    access: CloudAccess,
}

fn refused(code: &str) -> Refusal {
    Refusal {
        code: code.into(),
        details: Default::default(),
    }
}

fn reason(error: RunError) -> Refusal {
    refused(&error.code)
}

fn valid(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn route(id: &str) -> Result<(&str, &str), Refusal> {
    id.split_once('-')
        .filter(|(project, session)| valid(project, 64) && valid(session, 32))
        .ok_or_else(|| refused("session_missing"))
}

impl Desktop {
    pub fn new(access: CloudAccess) -> Self {
        Self { access }
    }

    pub fn projects(&self) -> Result<Snapshot<Vec<Project>>, Refusal> {
        let catalog = self.access.project_catalog().map_err(reason)?;
        let data = catalog
            .projects()
            .iter()
            .map(|project| Project {
                id: Some(project.id.clone()),
                available: Some(project.available),
                name: redact(&project.name, &"".into()),
                sessions: project
                    .sessions
                    .iter()
                    .map(|session| SessionSummary {
                        id: format!("{}-{}", project.id, session.id),
                        name: session.id.clone(),
                        status: match session.activity {
                            Activity::Terminal => Status::Term,
                            Activity::Running => Status::Now,
                            Activity::Waiting => Status::Ask,
                            Activity::Stopped => Status::Idle,
                        },
                        when: None,
                        route: None,
                    })
                    .collect(),
            })
            .collect();
        Ok(Snapshot {
            seq: Sequence::try_from(0).map_err(refused)?,
            data,
        })
    }

    /// One bounded poll. Only a cursor crosses IPC, including after a gap.
    pub fn follow(&self, id: &str, after: Sequence) -> Result<Option<SessionEvent>, Refusal> {
        let (project, session) = route(id)?;
        let path = self.access.recent_project(project).map_err(reason)?;
        let seq = self
            .access
            .session_pages(&path, session)
            .map_err(reason)?
            .sequence();
        match u64::from(seq).cmp(&after.into()) {
            std::cmp::Ordering::Less => Err(refused("invalid_cursor")),
            std::cmp::Ordering::Equal => Ok(None),
            std::cmp::Ordering::Greater => Ok(Some(SessionEvent::Changed { seq, id: id.into() })),
        }
    }

    pub fn act(&self, action: Action) -> ActionResult {
        match action {
            Action::ForgetProject { id } if valid(&id, 64) => match self.access.forget_project(&id)
            {
                Ok(true) => ActionResult::Done { session: None },
                Ok(false) => ActionResult::Stale,
                Err(error) => ActionResult::Refused {
                    reason: reason(error),
                },
            },
            _ => ActionResult::Refused {
                reason: refused("operation_unavailable"),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::{Status, test_client};
    use ievolve_core::AgentEvent;
    use ievolve_supervisor::Session;
    use std::fs;

    type Test = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn shell_routes_are_project_scoped_and_invalidation_never_contains_event_data() -> Test {
        let temp = tempfile::tempdir()?;
        let access = test_client(temp.path());
        let project = temp.path().join("shop");
        fs::create_dir(&project)?;
        let key = access.remember_project(&project)?;
        let root = access.consent.state_root(&project, true)?;
        let mut writer = Session::open(&root, &*access.credentials, None)?;
        let desktop = Desktop::new(access.clone());
        let snapshot = desktop.projects()?;
        let row = &snapshot.data[0];
        assert_eq!(row.name, "shop");
        assert_eq!(row.id.as_ref(), Some(&key));
        assert!(!serde_json::to_string(&snapshot)?.contains("projects/"));
        let session = &row.sessions[0];
        assert!(matches!(session.status, Status::Term));
        let zero = Sequence::try_from(0)?;
        assert!(desktop.follow(&session.id, zero)?.is_none());
        writer.record_event(&AgentEvent::Text("private payload".into()))?;
        let event = desktop.follow(&session.id, zero)?.ok_or("missed change")?;
        assert_eq!(
            serde_json::to_value(event)?,
            serde_json::json!({"seq":1,"id":session.id,"kind":"changed"})
        );
        assert!(desktop.follow(&session.id, Sequence::try_from(2)?).is_err());
        assert!(desktop.follow(writer.id(), zero).is_err());
        assert!(desktop.follow("../project/other", zero).is_err());
        drop(writer);
        assert!(matches!(
            desktop.projects()?.data[0].sessions[0].status,
            Status::Idle
        ));
        assert!(matches!(
            desktop.act(Action::ForgetProject { id: key.clone() }),
            ActionResult::Done { .. }
        ));
        assert!(desktop.follow(&session.id, zero).is_err());
        assert!(matches!(
            desktop.act(Action::ForgetProject { id: key }),
            ActionResult::Stale
        ));
        assert!(root.join("state.db").exists());
        Ok(())
    }
}
