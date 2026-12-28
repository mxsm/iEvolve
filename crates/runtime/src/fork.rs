//! Branch an immutable checkpoint locally without transferring project consent.
use crate::{CloudAccess, changes::Files};
use ievolve_core::RunError;
use ievolve_store::redact::redact;
use ievolve_supervisor::Session;
use secrecy::SecretString;
use std::path::Path;

fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}

fn permitted(relative: &Path, bytes: &[u8]) -> bool {
    // Scan recognizable token formats without requesting any provider key.
    permitted_with_key(relative, bytes, &"".into())
}

pub(crate) fn permitted_with_key(relative: &Path, bytes: &[u8], key: &SecretString) -> bool {
    if ievolve_tools::sensitive_snapshot_file(relative, bytes) {
        return false;
    }
    let path = relative.to_string_lossy();
    let text = String::from_utf8_lossy(bytes);
    redact(&path, key) == path && redact(&text, key) == text
}

impl CloudAccess {
    /// Create a fresh project and session at the checkpoint before this message.
    pub fn fork(
        &self,
        project: &Path,
        id: &str,
        message: usize,
        destination: &Path,
    ) -> Result<String, RunError> {
        self.fork_session(project, id, Some(message), destination)
    }

    /// Without a message, copy the project and conversation as they are now.
    pub fn fork_session(
        &self,
        project: &Path,
        id: &str,
        message: Option<usize>,
        destination: &Path,
    ) -> Result<String, RunError> {
        let state = self
            .consent
            .state_root(project, false)
            .map_err(|_| error("session_missing"))?;
        let _lease = self.control_for(&state, id)?;
        {
            let store = self.project_store(project)?;
            let quotes_memory = store
                .accessed_memory(id)
                .and_then(|loaded| Ok(loaded || store.showed_todo(id)?))
                .map_err(crate::memory::store_error)?;
            if quotes_memory {
                return Err(error("memory_scope_changed"));
            }
        }
        let source = Session::open(&state, &*self.credentials, Some(id))?;
        match message {
            Some(message) => drop(source.fork_snapshot(message)?),
            None => source.check_latest()?,
        }
        let target = std::path::absolute(destination).map_err(|_| error("fork_copy_failed"))?;
        if !matches!(self.consent.unused_project(&target), Ok(true)) {
            return Err(error("fork_destination_in_use"));
        }
        let files = Files::open(project, &state)?;
        let point = match message {
            Some(message) => source
                .fork_snapshot(message)?
                .parse()
                .map_err(|_| error("workspace_unavailable"))?,
            None => files
                .workspace()?
                .snapshot()
                .map_err(|_| error("workspace_unavailable"))?,
        };
        files
            .workspace()?
            .copy_checked(point, &target, permitted)
            .map_err(|e| match e {
                ievolve_workspace::Error::Rejected => error("fork_sensitive_snapshot"),
                _ => error("fork_copy_failed"),
            })?;

        // Once published, never remove or overwrite a copy on later errors.
        if !matches!(self.consent.allowed(&target), Ok(false)) {
            return Err(error("fork_destination_in_use"));
        }
        let initialize = || -> Result<String, RunError> {
            let new_root = self
                .consent
                .state_root(&target, true)
                .map_err(|_| error("invalid_state"))?;
            let new_files = Files::open(&target, &new_root)?;
            let snapshot = new_files
                .workspace()?
                .snapshot()
                .map_err(|_| error("workspace_unavailable"))?;
            let mut child = source.copy_to(message, &new_root, &*self.credentials)?;
            child.snapshot_taken(&snapshot.to_string())?;
            Ok(child.id().to_owned())
        };
        initialize().map_err(|_| error("fork_initialization_failed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Writes;
    use ievolve_core::{Effect, ModelRequest};
    use ievolve_store::{
        consent::ConsentStore,
        credentials::{CredentialError, Credentials},
    };
    use std::{
        collections::HashMap,
        fs,
        sync::{Arc, Mutex},
    };

    type Test = Result<(), Box<dyn std::error::Error>>;

    #[derive(Default)]
    struct Vault(Mutex<HashMap<String, SecretString>>);
    impl Credentials for Vault {
        fn save(&self, name: &str, value: &SecretString) -> Result<(), CredentialError> {
            assert!(name.starts_with("storage-"));
            self.0
                .lock()
                .map_err(|_| CredentialError::Unavailable)?
                .insert(name.into(), value.clone());
            Ok(())
        }
        fn get(&self, name: &str) -> Result<SecretString, CredentialError> {
            assert!(name.starts_with("storage-"));
            self.0
                .lock()
                .map_err(|_| CredentialError::Unavailable)?
                .get(name)
                .cloned()
                .ok_or(CredentialError::Missing)
        }
    }

    fn local(root: &Path) -> Result<CloudAccess, Box<dyn std::error::Error>> {
        let mut client = CloudAccess::system()?;
        client.consent = Arc::new(ConsentStore::new(root.join("s")));
        client.credentials = Arc::new(Vault::default());
        Ok(client)
    }

    #[test]
    fn fork_restores_files_and_conversation_to_a_new_unapproved_project() -> Test {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let project = root.join("a");
        let copy = root.join("b");
        fs::create_dir(&project)?;
        fs::write(project.join("code"), b"one")?;
        fs::write(project.join(".gitignore"), "ignored\n")?;
        fs::write(project.join("ignored"), b"private")?;
        fs::write(project.join(".env"), b"private")?;
        let client = local(root)?;
        client.set(&project, true)?;
        let state = client.consent.state_root(&project, true)?;
        let mut session = Session::open(&state, &*client.credentials, None)?;
        let id = session.id().to_owned();
        let mut files = Files::open(&project, &state)?;
        files.start(&mut session, &Writes::Disabled)?;
        let req: ModelRequest = serde_json::from_value(serde_json::json!({
            "model":"test","effort":"medium","max_output_tokens":128,
            "tools":[], "items":[{"type":"message","content":"first"}]
        }))?;
        session.sent(&req, &serde_json::to_vec(&req)?)?;
        session.completed(&[])?;
        fs::write(project.join("code"), b"two\r\n")?;
        files.start(&mut session, &Writes::Disabled)?;
        session.refuse(&[Effect::Unknown])?;
        fs::write(project.join("code"), b"three")?;
        drop(files);
        drop(session);
        let (owner, _) = client.claim(&project, Some(&id))?;
        assert!(client.fork(&project, &id, 2, &copy).is_err());
        assert!(!copy.exists());
        assert!(owner.fork(&project, &id, 3, &copy).is_err());
        assert!(!copy.exists());
        let child = owner.fork(&project, &id, 2, &copy)?;
        assert_ne!(id, child);
        assert_eq!(fs::read(copy.join("code"))?, b"two\r\n");
        assert!(!copy.join("ignored").exists());
        assert!(!copy.join(".env").exists());
        assert!(copy.join(".git").is_dir());
        assert!(client.consent.allowed(&project)?);
        assert!(!client.consent.allowed(&copy)?);
        let child_state = client.consent.state_root(&copy, false)?;
        let fork = Session::open(&child_state, &*client.credentials, Some(&child))?;
        assert_eq!(fork.refusals(), [Effect::Unknown]);
        assert_eq!(
            fork.history()?.ok_or("missing conversation")?.items,
            req.items
        );
        assert!(fork.latest_snapshot().is_some());
        assert!(client.watch(&copy, &id).is_err());
        assert!(client.watch(&copy, &child)?.is_empty());
        fs::write(copy.join("code"), b"local changes")?;
        assert!(owner.fork(&project, &id, 1, &copy).is_err());
        assert_eq!(fs::read(copy.join("code"))?, b"local changes");
        assert_eq!(fs::read(project.join("code"))?, b"three");
        assert_eq!(client.watch(&project, &id)?, [serde_json::to_vec(&req)?]);
        Ok(())
    }

    #[test]
    fn a_fork_without_a_message_copies_the_present_state() -> Test {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("a");
        let copy = dir.path().join("b");
        fs::create_dir(&project)?;
        fs::write(project.join("code"), "one")?;
        let client = local(dir.path())?;
        let state = client.consent.state_root(&project, true)?;
        let mut session = Session::open(&state, &*client.credentials, None)?;
        let id = session.id().to_owned();
        assert!(client.fork_session(&project, &id, None, &copy).is_err());
        let mut files = Files::open(&project, &state)?;
        files.start(&mut session, &Writes::Disabled)?;
        let req: ModelRequest = serde_json::from_value(serde_json::json!({
            "model":"test","effort":"medium","max_output_tokens":128,
            "tools":[], "items":[{"type":"message","role":"user","content":"first"}]
        }))?;
        session.sent(&req, &serde_json::to_vec(&req)?)?;
        session.completed(&[])?;
        fs::write(project.join("code"), "two")?;
        drop((files, session));
        let child = client.fork_session(&project, &id, None, &copy)?;
        assert_eq!(fs::read(copy.join("code"))?, b"two");
        let root = client.consent.state_root(&copy, false)?;
        let request = Session::open(&root, &*client.credentials, Some(&child))?.history()?;
        assert_eq!(request.map(|r| r.items.len()), Some(1));
        let headline = Session::headline(&root, &*client.credentials, &child)?;
        assert_eq!(headline.map(|h| h.text).as_deref(), Some("first"));
        Ok(())
    }

    #[test]
    fn fork_refuses_stale_consent_private_snapshots_and_overlapping_paths() -> Test {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let project = root.join("a");
        let destination = root.join("copy");
        let old = root.join("old");
        fs::create_dir(&project)?;
        fs::create_dir(&old)?;
        let client = local(root)?;
        client.set(&old, true)?;
        fs::remove_dir(&old)?;
        let state = client.consent.state_root(&project, true)?;
        let mut session = Session::open(&state, &*client.credentials, None)?;
        let id = session.id().to_owned();
        let mut files = Files::open(&project, &state)?;
        files.start(&mut session, &Writes::Disabled)?;
        fs::write(project.join("settings"), "ghp_syntheticExampleTokenOnly")?;
        files.start(&mut session, &Writes::Disabled)?;
        fs::write(project.join("settings"), "safe")?;
        fs::write(project.join("credentials.json"), "{}")?;
        files.start(&mut session, &Writes::Disabled)?;
        drop(files);
        drop(session);
        for (target, message, reason) in [
            (&old, 1, "fork_destination_in_use"),
            (&project.join("copy"), 1, "fork_copy_failed"),
            (&state.join("copy"), 1, "fork_destination_in_use"),
            (&destination, 2, "fork_sensitive_snapshot"),
            (&destination, 3, "fork_sensitive_snapshot"),
        ] {
            assert!(
                client
                    .fork(&project, &id, message, target)
                    .is_err_and(|e| e.code == reason),
                "{target:?}, {message}"
            );
            assert!(!target.exists());
        }
        fs::create_dir(&old)?;
        assert!(client.consent.allowed(&old)?);
        assert_eq!(fs::read(project.join("settings"))?, b"safe");
        Ok(())
    }
}
