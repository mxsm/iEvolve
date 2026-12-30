//! Disposable model access and state for one evaluation attempt.
use crate::{CloudAccess, Selection, access::NAME};
use ievolve_store::{
    consent::ConsentStore,
    credentials::{CredentialError, Credentials},
};
use secrecy::SecretString;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

pub(super) type Guard = Arc<dyn Fn() -> bool + Send + Sync>;
const UNAVAILABLE: &str = "Cannot create a private evaluation environment.";

struct Provider {
    project: PathBuf,
    consent: Arc<ConsentStore>,
    credentials: Arc<dyn Credentials>,
}

struct Disposable {
    provider: Option<Provider>,
    storage: OnceLock<(String, SecretString)>,
    guard: Guard,
}

impl Credentials for Disposable {
    fn save(&self, name: &str, value: &SecretString) -> Result<(), CredentialError> {
        if !name.starts_with("storage-") {
            return Err(CredentialError::Unavailable);
        }
        self.storage
            .set((name.into(), value.clone()))
            .map_err(|_| CredentialError::Unavailable)
    }

    fn get(&self, name: &str) -> Result<SecretString, CredentialError> {
        if name == NAME {
            let provider = self.provider.as_ref().ok_or(CredentialError::Missing)?;
            if !self.permits_model(false) {
                return Err(CredentialError::Unavailable);
            }
            return provider.credentials.get(NAME);
        }
        self.storage
            .get()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
            .ok_or(CredentialError::Missing)
    }

    // Recheck at dispatch too. Consent can change during credential lookup,
    // and local inference never asks for a provider credential.
    fn permits_model(&self, local: bool) -> bool {
        let allowed = match &self.provider {
            None => local,
            Some(p) => {
                !local
                    && matches!(p.consent.allowed(&p.project), Ok(true))
                    && p.credentials.permits_model(false)
            }
        };
        allowed && (self.guard)()
    }
}

pub(super) fn client(
    owner: &CloudAccess,
    project: &Path,
    selection: &Selection,
    root: &Path,
    guard: Guard,
) -> Result<CloudAccess, String> {
    let project = project.canonicalize().map_err(|_| UNAVAILABLE)?;
    owner
        .authorize_model(&project, selection)
        .map_err(|e| e.code)?;
    // Unrestricted projects can ask interactively. Evaluation cannot.
    if selection.deepseek() {
        return Err("unsupported_evaluation_provider".into());
    }
    if !selection.local() && !owner.check_consent(&project) {
        return Err("project_consent_required".into());
    }
    let tools = owner.command_tools(&project).map_err(|_| UNAVAILABLE)?;
    let root = root.canonicalize().map_err(|_| UNAVAILABLE)?;
    let work = root.join("work");
    if root.starts_with(&project)
        || project.starts_with(&root)
        || !work.is_dir()
        || work.canonicalize().map_err(|_| UNAVAILABLE)? != work
        || owner
            .consent
            .config_root()
            .canonicalize()
            .is_ok_and(|home| root.starts_with(&home) || home.starts_with(&root))
    {
        return Err(UNAVAILABLE.into());
    }

    // Only the caller's TempDir owns this state. Never reuse a previous
    // attempt's configuration, journal, grants, memory or credentials.
    let state = root.join("state");
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .recursive(false)
        .create(&state)
        .map_err(|_| UNAVAILABLE)?;
    let consent = Arc::new(ConsentStore::new(state));
    consent
        .set_tool_record(&work, &tools.record)
        .map_err(|_| UNAVAILABLE)?;
    let provider = if selection.local() {
        None
    } else {
        consent.set(&work, true).map_err(|_| UNAVAILABLE)?;
        Some(Provider {
            project,
            consent: owner.consent.clone(),
            credentials: owner.credentials.clone(),
        })
    };
    Ok(CloudAccess {
        bundled_skills: &[],
        selection: Some(selection.clone()),
        folder: None,
        lease: None,
        consent,
        credentials: Arc::new(Disposable {
            provider,
            storage: OnceLock::new(),
            guard,
        }),
        web_download: |_, _| (403, vec![]),
        endpoint: owner.endpoint.clone(),
        toolset: owner.toolset,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Level, Settings};
    use ievolve_core::{ModelProvider, ModelRequest, NewInput};
    use ievolve_model::openai::{PriceTable, Report};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

    type Test = Result<(), Box<dyn std::error::Error>>;

    #[derive(Default)]
    struct Vault(AtomicUsize);

    impl Credentials for Vault {
        fn save(&self, _: &str, _: &SecretString) -> Result<(), CredentialError> {
            panic!("evaluation wrote to the owner's vault")
        }

        fn get(&self, name: &str) -> Result<SecretString, CredentialError> {
            if name == "deepseek" {
                return Err(CredentialError::Missing);
            }
            assert_eq!(name, NAME);
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok("synthetic-provider-key".into())
        }
    }

    fn fixture(dir: &Path) -> std::io::Result<(CloudAccess, PathBuf, PathBuf, Arc<Vault>)> {
        let project = dir.join("project");
        let root = dir.join("attempt");
        fs::create_dir(&project)?;
        fs::create_dir_all(root.join("work"))?;
        let vault = Arc::new(Vault::default());
        let owner = CloudAccess {
            bundled_skills: &[("owner", "private")],
            selection: None,
            folder: Some(project.clone()),
            lease: None,
            consent: Arc::new(ConsentStore::new(dir.join("home"))),
            credentials: vault.clone(),
            web_download: |_, _| panic!("used owner's web access"),
            endpoint: "https://example.invalid".into(),
            toolset: Default::default(),
        };
        Ok((owner, project, root, vault))
    }

    #[test]
    fn private_state_only_inherits_the_model_and_authorized_toolchains() -> Test {
        let dir = tempfile::tempdir()?;
        let (owner, project, root, vault) = fixture(dir.path())?;
        let work = root.join("work");
        let settings = Settings {
            level: Level::Unrestricted,
            openai: true,
            deepseek: false,
            search: true,
            fetch: true,
            domains: ["example.org".into()].into(),
        };
        owner.configure_egress(&project, &settings)?;
        #[cfg(windows)]
        let folder = {
            let directory = dir.path().join("approved-tools");
            fs::create_dir(&directory)?;
            directory.to_str().ok_or("tool path")?.to_owned()
        };
        #[cfg(not(windows))]
        let folder = "/opt/test".to_owned();
        #[cfg(windows)]
        owner.set_sandbox_tools(&project, std::slice::from_ref(&folder))?;
        #[cfg(not(windows))]
        owner.consent.set_tool_record(
            &project,
            &ievolve_store::consent::ToolRecord::Paths(vec![folder.clone()]),
        )?;
        let selected = crate::select("gpt-6-luna", Some("low"))?;
        let run = client(&owner, &project, &selected, &root, Arc::new(|| true))?;
        assert_eq!(run.selection.as_ref(), Some(&selected));
        assert!(run.folder.is_none() && run.lease.is_none() && run.bundled_skills.is_empty());
        assert_eq!(run.sandbox_tools(&work)?, [folder]);
        assert_eq!(
            run.egress(&work)?,
            Settings {
                level: Level::Selected,
                openai: true,
                ..Settings::default()
            }
        );
        assert_eq!(
            (run.web_download)("https://example.org", &mut |_| true).0,
            403
        );
        assert!(run.credentials.save(NAME, &"fake".into()).is_err());
        assert!(run.credentials.get("unrelated").is_err());
        assert!(!run.collecting(&work)?);
        let state = run.consent.state_root(&work, false)?;
        assert!(state.starts_with(root.canonicalize()?));
        assert!(client(&owner, &project, &selected, &root, Arc::new(|| true)).is_err());

        let second = dir.path().join("second");
        fs::create_dir_all(second.join("work"))?;
        let other = client(&owner, &project, &selected, &second, Arc::new(|| true))?;
        assert!(!other.collecting(&second.join("work"))?);
        assert!(matches!(
            ievolve_store::Store::open_in(&state, &*other.credentials),
            Err(ievolve_store::StoreError::Credential)
        ));
        assert!(!run.collecting(&work)?);
        assert!(owner.consent.state_root(&project, false).is_err());
        assert_eq!(owner.egress(&project)?, settings);
        assert_eq!(vault.0.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[test]
    fn attempts_cannot_write_inside_the_project_or_its_private_storage() -> Test {
        let dir = tempfile::tempdir()?;
        let (owner, project, _, _) = fixture(dir.path())?;
        let local = crate::select(crate::LOCAL_MODEL, None)?;
        for original in [project.as_path(), owner.consent.config_root()] {
            let root = original.join("attempt");
            fs::create_dir_all(root.join("work"))?;
            assert!(client(&owner, &project, &local, &root, Arc::new(|| true)).is_err());
            assert!(!root.join("state").exists());
        }
        Ok(())
    }

    #[test]
    fn local_attempts_never_get_cloud_access_and_recheck_the_memory_guard() -> Test {
        let dir = tempfile::tempdir()?;
        let (owner, project, root, vault) = fixture(dir.path())?;
        for level in [Level::Local, Level::Unrestricted] {
            let policy = Settings {
                level,
                ..Settings::default()
            };
            owner.configure_egress(&project, &policy)?;
            assert!(
                client(
                    &owner,
                    &project,
                    &Selection::default(),
                    &root,
                    Arc::new(|| true)
                )
                .is_err()
            );
            assert_eq!(owner.egress(&project)?, policy);
        }
        owner.set(&project, true)?;
        let work = root.join("work");
        let local = crate::select(crate::LOCAL_MODEL, None)?;
        let live = Arc::new(AtomicBool::new(true));
        let check = live.clone();
        let run = client(
            &owner,
            &project,
            &local,
            &root,
            Arc::new(move || check.load(Ordering::SeqCst)),
        )?;
        assert_eq!(run.egress(&work)?, Settings::default());
        assert!(run.credentials.get(NAME).is_err());
        let audit = run.model_audit(work.clone(), None);
        audit("localhost")?;
        live.store(false, Ordering::SeqCst);
        assert!(audit("localhost").is_err());
        assert_eq!(run.connections(&work)?.len(), 1);
        assert!(owner.connections(&project)?.is_empty());
        assert_eq!(vault.0.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[tokio::test]
    async fn cloud_retries_respect_live_owner_consent_and_memory_guard() -> Test {
        for revoke_consent in [true, false] {
            let dir = tempfile::tempdir()?;
            let (mut owner, project, root, vault) = fixture(dir.path())?;
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .respond_with(ResponseTemplate::new(503).insert_header("retry-after-ms", "1"))
                .expect(1)
                .mount(&server)
                .await;
            owner.endpoint = server.uri();
            owner.set(&project, true)?;
            let live = Arc::new(AtomicBool::new(true));
            let check = live.clone();
            let selected = Selection::default();
            let run = client(
                &owner,
                &project,
                &selected,
                &root,
                Arc::new(move || check.load(Ordering::SeqCst)),
            )?;
            let target = project.clone();
            let revoke = owner.clone();
            let transport =
                run.provider(root.join("work"), PriceTable::default(), move |report| {
                    if matches!(report, Report::Retry { .. }) {
                        if revoke_consent {
                            assert!(revoke.set(&target, false).is_ok());
                        } else {
                            live.store(false, Ordering::SeqCst);
                        }
                    }
                })?;
            let mut stream = transport
                .stream(&ModelRequest {
                    model: selected.model,
                    effort: selected.effort,
                    tools: [].into(),
                    items: vec![transport.encode(NewInput::User("test".into()))?],
                    max_output_tokens: 128,
                })
                .await?;
            assert!(matches!(
                stream.next().await,
                Some(Err(ievolve_core::ModelError::NeedsUser { .. }))
            ));
            assert_eq!(vault.0.load(Ordering::SeqCst), 1);
            assert_eq!(owner.check_consent(&project), !revoke_consent);
        }
        Ok(())
    }
}
