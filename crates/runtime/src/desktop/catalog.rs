//! Local navigation metadata. A catalog subscription never owns a session.
use crate::{CloudAccess, control::Lease};
use ievolve_core::RunError;
use ievolve_store::{
    Store, StoreError,
    consent::{ConsentStore, RecentProject},
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::{Duration, SystemTime},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Running,
    Waiting,
    Terminal,
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogSession {
    pub id: String,
    pub created_at: i64,
    pub activity: Activity,
    journal_len: u64,
    pub(crate) journal_modified: SystemTime,
}

impl CatalogSession {
    /// Absolute UTC for sorting across projects. The webview localizes it at display time.
    pub(super) fn last_activity(&self) -> Option<String> {
        let elapsed = self
            .journal_modified
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()?;
        let at = time::OffsetDateTime::from_unix_timestamp(i64::try_from(elapsed.as_secs()).ok()?)
            .ok()?;
        Some(format!(
            "{}T{:02}:{:02}:{:02}.{:03}Z",
            at.date(),
            at.hour(),
            at.minute(),
            at.second(),
            elapsed.subsec_millis()
        ))
    }

    pub(super) fn revision(&self) -> String {
        let time = self
            .journal_modified
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        format!("{}-{}", self.journal_len, time.as_nanos())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogProject {
    pub id: String,
    pub name: String,
    pub available: bool,
    pub sessions: Vec<CatalogSession>,
}

/// A snapshot and its change subscription share one baseline. Keeping a
/// subscription alive does not keep the originating controller alive.
pub struct Catalog {
    reader: Reader,
    projects: Vec<CatalogProject>,
}

#[derive(Clone)]
struct Reader {
    consent: Arc<ConsentStore>,
    owner: Weak<Lease>,
}

impl Catalog {
    pub fn projects(&self) -> &[CatalogProject] {
        &self.projects
    }

    /// Coalesce changes between polls. The caller reloads affected views from
    /// their last event cursor, including any events committed during setup.
    pub async fn changed(&mut self) -> Result<(), RunError> {
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let reader = self.reader.clone();
            let projects = tokio::task::spawn_blocking(move || reader.read())
                .await
                .map_err(|_| failed())??;
            if self.projects != projects {
                self.projects = projects;
                return Ok(());
            }
        }
    }
}

fn failed() -> RunError {
    RunError {
        code: "project_catalog_unavailable".into(),
    }
}

impl Reader {
    fn read(&self) -> Result<Vec<CatalogProject>, RunError> {
        let records = self.consent.recent_projects().map_err(|_| failed())?;
        Ok(records
            .into_iter()
            .map(|record| {
                // Keep a missing or unsafe project removable. Never substitute a
                // different directory or hide the other projects on a read error.
                let sessions = retry(|| self.sessions(&record)).ok();
                let name = record
                    .path
                    .file_name()
                    .unwrap_or_else(|| record.path.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                CatalogProject {
                    id: record.id,
                    name,
                    available: sessions.is_some(),
                    sessions: sessions.unwrap_or_default(),
                }
            })
            .collect())
    }

    fn sessions(&self, project: &RecentProject) -> Result<Vec<CatalogSession>, StoreError> {
        let Some(root) = self
            .consent
            .recent_state_root(project)
            .map_err(|_| StoreError::Corrupt)?
        else {
            return Ok(Vec::new());
        };
        sessions(&root, self.owner.upgrade().as_deref())
    }
}

/// A checkpoint can briefly change the set of WAL files.
pub(crate) fn retry<T>(read: impl Fn() -> Result<T, StoreError>) -> Result<T, StoreError> {
    match read() {
        Err(StoreError::Busy) => {
            std::thread::sleep(Duration::from_millis(10));
            read()
        }
        other => other,
    }
}

pub(crate) fn sessions(
    root: &Path,
    owner: Option<&Lease>,
) -> Result<Vec<CatalogSession>, StoreError> {
    Store::listed_sessions(root)?
        .into_iter()
        .map(|session| {
            let controller = root.join(format!("{}.controller", session.id));
            let waiting = owner.and_then(|owner| owner.waiting_for(&controller));
            // A fresh JSON run can own just the journal. Interactive clients
            // retain the outer controller lease even between turns.
            let activity = match waiting {
                Some(true) => Activity::Waiting,
                Some(false) if session.writing => Activity::Running,
                None if session.writing || Store::is_locked(&controller)? => Activity::Terminal,
                _ => Activity::Stopped,
            };
            Ok(CatalogSession {
                id: session.id,
                created_at: session.created_at,
                activity,
                journal_len: session.journal_len,
                journal_modified: session.journal_modified,
            })
        })
        .collect()
}

impl CloudAccess {
    /// Register a folder selected by the user without opening a session or
    /// authorizing any operation in that project.
    pub fn remember_project(&self, project: &Path) -> Result<String, RunError> {
        self.consent.remember_project(project).map_err(|_| failed())
    }

    pub fn forget_project(&self, id: &str) -> Result<bool, RunError> {
        self.consent.forget_project(id).map_err(|_| failed())
    }

    /// Resolve only a registered, still available project, never a path
    /// provided by a page. Authorization remains specific to each operation.
    pub fn recent_project(&self, id: &str) -> Result<PathBuf, RunError> {
        let entry = self
            .consent
            .recent_projects()
            .map_err(|_| failed())?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| RunError {
                code: "project_missing".into(),
            })?;
        self.consent
            .recent_state_root(&entry)
            .map_err(|_| RunError {
                code: "project_missing".into(),
            })?;
        Ok(entry.path)
    }

    /// Call on a blocking worker. The list needs no provider or vault access.
    pub fn project_catalog(&self) -> Result<Catalog, RunError> {
        let reader = Reader {
            consent: self.consent.clone(),
            owner: self.lease.as_ref().map(Arc::downgrade).unwrap_or_default(),
        };
        Ok(Catalog {
            projects: reader.read()?,
            reader,
        })
    }
}

#[cfg(test)]
mod tests;
