//! A writer lease spans the idle time between interactive requests.
use crate::CloudAccess;
use ievolve_core::RunError;
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicUsize},
};

mod prompt;
mod submissions;

pub(crate) struct Lease {
    path: PathBuf,
    _file: File,
    prompts: AtomicUsize,
}

impl Lease {
    fn new(path: PathBuf, file: File) -> Self {
        Self {
            path,
            _file: file,
            prompts: AtomicUsize::new(0),
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        // A concurrent fork can retain a duplicate descriptor until exec.
        // The last controller owns the lock, independent of that duplicate.
        let _ = self._file.unlock();
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn controller_release_with_duplicated_descriptor() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("controller");
    let file = File::create(&path)?;
    file.try_lock()?;
    let _inherited = file.try_clone()?;
    let other = File::open(&path)?;
    let lease = Arc::new(Lease::new(path, file));
    let owner = lease.clone();
    drop(lease);
    assert!(matches!(
        other.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    drop(owner);
    other.try_lock()?;
    Ok(())
}

pub(crate) use ievolve_supervisor::TaskScope as Context;

#[derive(Clone, Default)]
pub struct Control {
    pub(crate) kernel: ievolve_kernel::Control,
    pub(crate) context: Option<Arc<Context>>,
    pub(crate) display: Arc<Mutex<Vec<String>>>,
    pub(crate) skip_packs: bool,
    pub(crate) command: bool,
    pub(crate) approvals: crate::SessionApprovals,
    /// Test the normal controller with an unavailable command backend.
    #[cfg(test)]
    pub(crate) no_command_sandbox: bool,
    /// Run this command instead of asking the model.
    pub(crate) typed: Option<String>,
    #[cfg(feature = "learning")]
    intervention: Option<Arc<crate::eval::intervention::Intervention>>,
    jobs: Arc<Mutex<Vec<String>>>,
}

impl Control {
    #[cfg(feature = "learning")]
    pub(crate) fn evaluation(value: crate::eval::intervention::Intervention) -> Self {
        Self {
            intervention: Some(Arc::new(value)),
            ..Self::default()
        }
    }

    #[cfg(feature = "learning")]
    pub(crate) fn intervention(&self) -> Option<&crate::eval::intervention::Intervention> {
        self.intervention.as_deref()
    }

    /// Skip approved packs for this native task, including its interrupted attempts.
    #[must_use]
    pub fn without_packs(mut self) -> Self {
        self.skip_packs = true;
        self
    }

    /// Mark a task that runs without the interface, so lists can say so.
    #[must_use]
    pub fn from_command(mut self) -> Self {
        self.command = true;
        self
    }

    /// Run a command that the user typed, under the options of the message. The
    /// model does not take part. It sees the result in the next message.
    #[must_use]
    pub fn with_command(mut self, command: String) -> Self {
        self.typed = Some(command);
        self
    }

    /// Share the approvals that last for a session between its messages.
    #[must_use]
    pub fn with_approvals(mut self, approvals: crate::SessionApprovals) -> Self {
        self.approvals = approvals;
        self
    }

    pub(crate) fn child(&self) -> Self {
        Self {
            kernel: self.kernel.child(),
            context: self.context.clone(),
            display: Default::default(),
            skip_packs: self.skip_packs,
            command: false,
            // A subagent never inherits what the user allowed for the task.
            approvals: Default::default(),
            #[cfg(test)]
            no_command_sandbox: self.no_command_sandbox,
            typed: None,
            #[cfg(feature = "learning")]
            intervention: self.intervention.clone(),
            jobs: Default::default(),
        }
    }

    pub fn jobs(&self) -> Vec<String> {
        self.jobs.lock().map(|v| v.clone()).unwrap_or_default()
    }
    pub(crate) fn jobs_changed(&self, jobs: Vec<String>) {
        if let Ok(mut list) = self.jobs.lock() {
            *list = jobs;
        }
    }
    pub fn pause_state(&self) -> crate::PauseState {
        if self.typed.is_some() {
            crate::PauseState::Inactive
        } else {
            self.kernel.pause_state()
        }
    }
    pub fn pause_pending(&self) -> bool {
        self.kernel.pause_pending()
    }
    pub fn request_pause(&self, token: u64) -> bool {
        self.typed.is_none() && self.kernel.request_pause(token)
    }
    pub fn resume_paused(&self, token: u64) -> bool {
        self.typed.is_none() && self.kernel.resume_paused(token)
    }
    pub fn cancelled(&self) -> bool {
        self.kernel.cancelled()
    }
    pub fn cancel(&self) {
        self.kernel.cancel();
    }
    pub fn steer(&self, message: String) {
        self.kernel.steer(message);
    }
    pub fn take_pending(&self) -> Vec<String> {
        self.kernel.take_pending()
    }
}

#[test]
fn child_jobs_do_not_replace_the_parent_job_list() {
    let parent = Control::default();
    parent.jobs_changed(vec!["main".into()]);
    let child = parent.child();
    assert!(child.jobs().is_empty());
    child.jobs_changed(vec!["subtask".into()]);
    assert_eq!(parent.jobs(), ["main"]);
    parent.cancel();
    assert!(child.cancelled());
}

fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}

impl CloudAccess {
    pub(crate) fn control_for(&self, root: &Path, id: &str) -> Result<Arc<Lease>, RunError> {
        if id.len() != 32 || !id.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f')) {
            return Err(error("invalid_session"));
        }
        let path = root.join(format!("{id}.controller"));
        if let Some(lease) = &self.lease
            && lease.path == path
        {
            return Ok(lease.clone());
        }
        let file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|_| error("session_failed"))?;
        file.try_lock().map_err(|e| match e {
            std::fs::TryLockError::WouldBlock => error("session_busy"),
            _ => error("session_failed"),
        })?;
        // Serialize the reservation check with evaluation admission. Replaying
        // a held-out conversation would expose its original inputs and answers.
        if ievolve_store::Store::wait_in(root, &*self.credentials)
            .and_then(|store| store.is_holdout_session(id))
            .map_err(|_| error("session_failed"))?
        {
            return Err(error("evaluation_session_reserved"));
        }
        Ok(Arc::new(Lease::new(path, file)))
    }

    /// Give up the claimed session, so that the client can start another one.
    #[must_use]
    pub fn released(mut self) -> Self {
        self.lease = None;
        self
    }

    /// Keep the returned client alive for the entire interactive session.
    /// Observers use the unclaimed client and cannot answer a controller's prompts.
    pub fn claim(&self, project: &Path, id: Option<&str>) -> Result<(Self, String), RunError> {
        if id.is_none() {
            self.authorize_model(project, &self.selection.clone().unwrap_or_default())?;
        }
        let root = self
            .consent
            .state_root(project, id.is_none())
            .map_err(|_| error("session_missing"))?;
        let mut client = self.clone();
        let id = match id {
            Some(id) => {
                client.lease = Some(self.control_for(&root, id)?);
                ievolve_supervisor::Session::open(&root, &*self.credentials, Some(id))?;
                id.to_owned()
            }
            None => {
                let mut session =
                    ievolve_supervisor::Session::open(&root, &*self.credentials, None)?;
                let choice = self.selection.clone().unwrap_or_default();
                session.select_model(&choice.model, &choice.effort)?;
                client.selection = Some(choice);
                client.lease = Some(self.control_for(&root, session.id())?);
                session.id().into()
            }
        };
        Ok((client, id))
    }
}
