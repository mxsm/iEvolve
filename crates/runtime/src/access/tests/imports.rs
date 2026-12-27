use super::*;
use sha2::{Digest, Sha256};

const ID: &str = "external-message-compat";

fn example(root: &Path) -> Result<(PathBuf, PathBuf)> {
    let project = root.join("project");
    let folder = root.join(ID);
    fs::create_dir(&project)?;
    fs::create_dir_all(folder.join("cases"))?;
    let sample = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/packs")
        .join(ID);
    for file in [
        "SKILL.md",
        "policy.toml",
        "checks.toml",
        "cases/internal.toml",
        "cases/public.toml",
    ] {
        fs::copy(sample.join(file), folder.join(file))?;
    }
    Ok((project, folder))
}

#[tokio::test]
async fn invalid_imports_are_rejected_before_creating_project_state() -> Result {
    let tmp = tempfile::tempdir()?;
    let (project, folder) = example(tmp.path())?;
    let server = MockServer::start().await;
    let access = temporary(tmp.path(), &server, Arc::new(FakeStore::default()));
    let policy = folder.join("policy.toml");
    let original = fs::read_to_string(&policy)?;
    for field in [
        "permissions = ['write']",
        "approved = true",
        "acceptance = []",
        "source = 'review'",
    ] {
        fs::write(&policy, format!("{field}\n{original}"))?;
        assert!(access.add_pack(&project, &folder).is_err(), "{field}");
    }
    fs::write(policy, original)?;
    fs::remove_file(folder.join("cases/internal.toml"))?;
    assert!(access.add_pack(&project, &folder).is_err());
    assert!(access.consent.state_root(&project, false).is_err());
    assert!(access.pack_versions(&project)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn importing_a_user_draft_stays_offline_and_local_to_one_project() -> Result {
    let tmp = tempfile::tempdir()?;
    let (project, folder) = example(tmp.path())?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let access = temporary(tmp.path(), &server, vault.clone());
    let marker = tmp.path().join("ran");
    let command = serde_json::to_string(&format!("echo ran > \"{}\"", marker.display()))?;
    fs::write(
        folder.join("checks.toml"),
        format!("[checks]\nreplay-old-messages = {command}\n"),
    )?;
    let original = ievolve_tools::pack::read(&folder)?;
    let draft = access.add_pack(&project, &folder)?;
    assert_eq!(draft.id, ID);
    assert_eq!(draft.version, 1);
    assert_eq!(draft.source, "user");
    assert_eq!((draft.offer_id, draft.review_id), (None, None));
    assert_eq!(draft.state, "draft");
    assert_eq!(draft.effect_claim, "unproven");
    drop(access);
    fs::rename(folder, tmp.path().join("moved"))?;

    let reopened = temporary(tmp.path(), &server, vault.clone());
    let saved = reopened.show_pack(&project, ID, None)?;
    assert_eq!(saved.version, draft);
    let json = serde_json::to_value(&saved)?;
    assert_eq!(json["source"], "user");
    assert_eq!(json["effect_claim"], "unproven");
    assert_eq!(json["contents"]["skill"], original.skill);
    assert_eq!(saved.source.skill, original.skill);
    assert_eq!(saved.source.policy, original.policy);
    assert_eq!(saved.source.checks, original.checks);
    assert_eq!(saved.source.cases, original.cases);
    let hash = Sha256::digest(serde_json::to_vec(&saved.source)?);
    assert_eq!(draft.content_sha, hex::encode(hash));
    assert_eq!(reopened.pack_versions(&project)?, [draft]);
    let other = tmp.path().join("other");
    fs::create_dir(&other)?;
    assert!(reopened.pack_versions(&other)?.is_empty());
    assert!(reopened.show_pack(&other, ID, Some(1)).is_err());

    let queue = reopened.background(&project)?.status()?;
    assert_eq!(queue.settings, ievolve_evolve::Settings::default());
    assert!(queue.pending.is_empty());
    assert!(!reopened.collecting(&project)?);
    assert!(!reopened.is_skill(&project, ID));
    assert_eq!(
        reopened.egress(&project)?,
        crate::egress::Settings::default()
    );
    assert!(reopened.connections(&project)?.is_empty());
    assert!(fs::read_dir(&project)?.next().is_none());
    assert!(!marker.try_exists()?);
    assert_eq!(vault.reads.load(Ordering::SeqCst), 0);
    let requests = server.received_requests().await.ok_or("request log")?;
    assert!(requests.is_empty());
    Ok(())
}

#[tokio::test]
async fn versions_keep_their_own_text_and_reject_a_substituted_bundle() -> Result {
    let tmp = tempfile::tempdir()?;
    let (project, folder) = example(tmp.path())?;
    let server = MockServer::start().await;
    let access = temporary(tmp.path(), &server, Arc::new(FakeStore::default()));
    let first = access.add_pack(&project, &folder)?;
    assert_eq!(access.add_pack(&project, &folder)?, first);
    let skill = folder.join("SKILL.md");
    let original = fs::read_to_string(&skill)?;
    let changed = format!("{original}\nKeep a sample from each release.\n");
    fs::write(skill, &changed)?;
    assert!(access.add_pack(&project, &folder).is_err());

    let policy = folder.join("policy.toml");
    let next = fs::read_to_string(&policy)?.replace("version = 1", "version = 2");
    fs::write(policy, next)?;
    let second = access.add_pack(&project, &folder)?;
    assert_eq!(second.parent_version, Some(1));
    assert_eq!(second.version, 2);
    assert_ne!(first.content_sha, second.content_sha);
    let latest = access.show_pack(&project, ID, None)?;
    assert_eq!(latest.version, second);
    assert_eq!(latest.source.skill, changed);
    let earlier = access.show_pack(&project, ID, Some(1))?;
    assert_eq!(earlier.version, first);
    assert_eq!(earlier.source.skill, original);
    assert!(access.show_pack(&project, ID, Some(3)).is_err());

    let blobs = access.consent.state_root(&project, false)?.join("blobs");
    let old = blobs.join(&first.content_sha);
    let current = blobs.join(&second.content_sha);
    assert_eq!(access.pack_versions(&project)?, [second, first]);
    fs::copy(old, current)?;
    assert!(access.show_pack(&project, ID, None).is_err());
    assert!(access.pack_versions(&project).is_err());
    Ok(())
}

#[tokio::test]
async fn user_import_cannot_occupy_a_future_review_id() -> Result {
    let tmp = tempfile::tempdir()?;
    let (project, folder) = example(tmp.path())?;
    let server = MockServer::start().await;
    let access = temporary(tmp.path(), &server, Arc::new(FakeStore::default()));
    let id = crate::pack::proposal::pack_id(&"a".repeat(64));
    for name in ["SKILL.md", "policy.toml"] {
        let path = folder.join(name);
        fs::write(&path, fs::read_to_string(&path)?.replace(ID, &id))?;
    }
    assert!(crate::pack::check_pack(&folder).is_ok());
    assert!(access.add_pack(&project, &folder).is_err());
    assert!(access.consent.state_root(&project, false).is_err());
    Ok(())
}
