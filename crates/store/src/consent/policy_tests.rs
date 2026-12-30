use super::*;

type Test = Result<(), Box<dyn std::error::Error>>;

fn unrestricted() -> Settings {
    Settings {
        level: Level::Unrestricted,
        ..Settings::default()
    }
}

fn connection(domain: &str) -> Connection {
    Connection {
        kind: "model".into(),
        domain: domain.into(),
        outcome: "allowed".into(),
        timestamp: 123,
        address: None,
    }
}

#[test]
fn legacy_grants_are_provider_only_and_the_repository_has_no_vote() -> Test {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir_all(project.join(".ievolve"))?;
    fs::write(
        project.join(".ievolve/consent.json"),
        serde_json::to_vec(&unrestricted())?,
    )?;
    let store = ConsentStore::new(temp.path().join("state"));
    assert_eq!(store.settings(&project)?, Settings::default());
    assert!(store.connections(&project)?.is_empty());
    assert!(!store.home.exists());
    let (path, id) = store.location(&project, true)?;
    for value in [false, true] {
        fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({"project":id,"openai":value}))?,
        )?;
        let settings = store.settings(&project)?;
        assert_eq!(settings.openai, value);
        assert!(!settings.deepseek);
        assert_eq!(
            settings.level,
            if value { Level::Selected } else { Level::Local }
        );
        assert!(settings.domains.is_empty());
        assert!(store.approve_domain(&project, "example.org").is_err());
        assert!(store.approve_openai(&project).is_err());
    }
    store.set(&project, false)?;
    assert_eq!(store.settings(&project)?, Settings::default());
    Ok(())
}

#[test]
fn adding_deepseek_to_a_pre_memory_record_never_upgrades_its_openai_grant() -> Test {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("work");
    fs::create_dir(&project)?;
    let store = ConsentStore::new(temp.path().join("state"));
    let (path, id) = store.location(&project, true)?;
    for legacy in [
        serde_json::json!({"project":id,"openai":true}),
        serde_json::json!({"project":id,"openai":true,"level":"Selected","domains":[]}),
    ] {
        fs::write(&path, serde_json::to_vec(&legacy)?)?;
        let before = store.settings(&project)?;
        assert!(before.openai && !before.deepseek);
        assert_eq!(store.settings(&project)?, before);
        let mut both = before.clone();
        both.deepseek = true;
        store.replace_settings(&project, &before, &both, false)?;
        let reopened = ConsentStore::new(store.home.clone());
        assert_eq!(reopened.settings(&project)?, both);
        assert!(!reopened.memory_allowed(&project)?);
        assert!(
            store
                .replace_settings(&project, &before, &before, false)
                .is_err()
        );
        store.set(&project, false)?;
        let isolated = store.settings(&project)?;
        assert!(isolated.deepseek && !isolated.openai);
        assert_eq!(isolated.level, Level::Selected);
        let mut invalid = isolated;
        invalid.level = Level::Local;
        assert!(store.configure(&project, &invalid).is_err());
    }
    Ok(())
}

#[test]
fn approvals_for_model_and_commands_are_independent() -> Test {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("repo");
    fs::create_dir(&project)?;
    let store = ConsentStore::new(temp.path().join("state"));
    store.set(&project, true)?;
    assert!(store.settings(&project)?.domains.is_empty());
    store.configure(&project, &unrestricted())?;
    store.approve_domain(&project, "api.openai.com")?;
    assert!(!store.allowed(&project)?);
    store.approve_openai(&project)?;
    assert!(store.allowed(&project)?);
    store.set(&project, true)?;
    assert_eq!(store.settings(&project)?.level, Level::Unrestricted);
    store.set(&project, false)?;
    assert_eq!(
        store.settings(&project)?.domains,
        BTreeSet::from(["api.openai.com".into()])
    );
    assert!(!store.allowed(&project)?);
    let selected = Settings {
        level: Level::Selected,
        openai: true,
        deepseek: false,
        search: false,
        fetch: false,
        domains: BTreeSet::from(["example.org".into()]),
    };
    store.configure(&project, &selected)?;
    store.set(&project, false)?;
    assert_eq!(
        store.settings(&project)?,
        Settings {
            openai: false,
            ..selected
        }
    );
    Ok(())
}

#[test]
fn invalid_records_cannot_restore_or_raise_consent() -> Test {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("repo");
    fs::create_dir(&project)?;
    let store = ConsentStore::new(temp.path().join("state"));
    store.configure(&project, &unrestricted())?;
    for domain in [
        "",
        "*",
        "*.example.org",
        "a..example",
        "https://a",
        "a\nother",
        "a:443",
        "../private",
        "a.test/path",
        "测试.org",
    ] {
        assert!(store.approve_domain(&project, domain).is_err());
        assert!(store.log(&project, &connection(domain)).is_err());
    }
    assert!(
        store
            .configure(
                &project,
                &Settings {
                    openai: true,
                    ..Default::default()
                }
            )
            .is_err()
    );
    assert_eq!(store.settings(&project)?, unrestricted());
    let (path, id) = store.location(&project, false)?;
    for bad in [
        serde_json::json!({"project":id,"openai":true,"level":null}),
        serde_json::json!({"project":id,"openai":true,"level":"Local","domains":[]}),
        serde_json::json!({"project":id,"openai":true,"level":"Unrestricted"}),
        serde_json::json!({"project":id,"openai":true,"unexpected":true}),
    ] {
        let bytes = serde_json::to_vec(&bad)?;
        fs::write(&path, &bytes)?;
        assert!(store.allowed(&project).is_err());
        assert!(store.approve_openai(&project).is_err());
        assert!(store.set(&project, true).is_err());
        assert_eq!(fs::read(&path)?, bytes);
    }
    Ok(())
}

#[test]
fn metadata_is_scoped_to_the_project_and_rejects_links() -> Test {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("repo");
    let other = temp.path().join("other");
    fs::create_dir(&project)?;
    fs::create_dir(&other)?;
    let store = ConsentStore::new(temp.path().join("state"));
    let records = [
        connection("invalid"),
        connection("127.0.0.1"),
        connection("api.openai.com"),
    ];
    for item in &records {
        store.log(&project, item)?;
    }
    assert_eq!(store.connections(&project)?, records);
    assert!(store.connections(&other)?.is_empty());
    let mut bad = records[0].clone();
    bad.kind = "GET /private".into();
    assert!(store.log(&project, &bad).is_err());
    assert!(store.log(temp.path(), &records[0]).is_err());
    assert_eq!(fs::read_dir(&project)?.count(), 0);
    let (grant, id) = store.location(&project, true)?;
    let log = store.home.join(format!("{id}.connections"));
    let alias = project.join("alias");
    fs::hard_link(&log, &alias)?;
    let old = fs::read(&alias)?;
    assert!(store.log(&project, &records[0]).is_err());
    assert!(store.connections(&project).is_err());
    assert_eq!(fs::read(&alias)?, old);
    fs::remove_file(&alias)?;
    fs::write(&log, "corrupt")?;
    assert!(store.connections(&project).is_err());
    assert!(store.log(&project, &records[0]).is_err());
    store.set(&project, true)?;
    fs::hard_link(&grant, &alias)?;
    assert!(store.allowed(&project).is_err());
    assert!(store.approve_domain(&project, "test.example").is_err());
    Ok(())
}

#[test]
fn independent_writers_cannot_drop_events_or_revive_a_revoked_level() -> Test {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("repo");
    fs::create_dir(&project)?;
    let store = ConsentStore::new(temp.path().join("state"));
    store.configure(&project, &unrestricted())?;
    let domains: BTreeSet<_> = (0..16).map(|i| format!("host{i}.example.org")).collect();
    std::thread::scope(|s| {
        for name in &domains {
            s.spawn(|| {
                assert!(store.approve_domain(&project, name).is_ok());
                assert!(store.log(&project, &connection(name)).is_ok());
            });
        }
    });
    assert_eq!(store.settings(&project)?.domains, domains);
    let rows = store.connections(&project)?;
    assert_eq!(rows.len(), domains.len());
    assert_eq!(
        rows.into_iter().map(|r| r.domain).collect::<BTreeSet<_>>(),
        domains
    );
    std::thread::scope(|s| {
        s.spawn(|| assert!(store.configure(&project, &Settings::default()).is_ok()));
        for name in &domains {
            s.spawn(|| {
                let _ = store.approve_domain(&project, name);
            });
            s.spawn(|| {
                let _ = store.approve_openai(&project);
            });
        }
    });
    assert_eq!(store.settings(&project)?, Settings::default());
    Ok(())
}

#[test]
fn processes_share_policy_and_audit_locks() -> Test {
    const CHILD: &str = "IEVOLVE_TEST_CONSENT_WRITER";
    const NAME: &str = "IEVOLVE_TEST_CONSENT_DOMAIN";
    if let Some(root) = std::env::var_os(CHILD) {
        let dir = std::env::current_dir()?;
        assert_eq!(dir.canonicalize()?, Path::new(&root).canonicalize()?);
        let store = ConsentStore::new(dir.join("state"));
        let project = dir.join("repo");
        let name = std::env::var(NAME)?;
        store.approve_domain(&project, &name)?;
        for _ in 0..8 {
            store.log(&project, &connection(&name))?;
        }
        return Ok(());
    }
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("repo");
    fs::create_dir(&project)?;
    let store = ConsentStore::new(temp.path().join("state"));
    store.configure(&project, &unrestricted())?;
    let exe = std::env::current_exe()?;
    let domains: BTreeSet<_> = (0..4).map(|i| format!("child{i}.example.org")).collect();
    let dir = temp.path();
    let executable = exe.as_path();
    std::thread::scope(|scope| {
        for domain in &domains {
            scope.spawn(move || {
                let result = std::process::Command::new(executable)
                    .args([
                        "--exact",
                        "consent::policy_tests::processes_share_policy_and_audit_locks",
                    ])
                    .current_dir(dir)
                    .env_clear()
                    .env(CHILD, dir)
                    .env(NAME, domain)
                    .output();
                assert!(
                    matches!(&result,Ok(entry) if entry.status.success()),
                    "{result:?}"
                );
            });
        }
    });
    assert_eq!(store.settings(&project)?.domains, domains);
    let rows = store.connections(&project)?;
    assert_eq!(rows.len(), 32);
    for domain in domains {
        assert_eq!(rows.iter().filter(|r| r.domain == domain).count(), 8);
    }
    Ok(())
}
#[test]
fn search_needs_its_own_provider_grant_and_does_not_return_after_revocation() -> Test {
    let root = tempfile::tempdir()?;
    let store = ConsentStore::new(root.path().join("state"));
    let project = tempfile::tempdir()?;
    let p = project.path();
    let mut grant = Settings {
        level: Level::Selected,
        search: true,
        fetch: false,
        ..Default::default()
    };
    assert!(store.configure(p, &grant).is_err());
    grant.openai = true;
    store.configure(p, &grant)?;
    assert!(store.settings(p)?.search);
    store.set(p, false)?;
    store.set(p, true)?;
    assert!(!store.settings(p)?.search);
    let mut row = connection("example.org");
    row.kind = "web_fetch".into();
    for bad in [
        "https://elsewhere.org/a",
        "https://example.org/a?secret",
        "https://example.org/#a",
        "https://example.org/\n",
    ] {
        row.address = Some(bad.into());
        assert!(store.log(p, &row).is_err());
    }
    row.address = Some("https://example.org/docs".into());
    store.log(p, &row)?;
    assert_eq!(store.connections(p)?, vec![row]);
    Ok(())
}
