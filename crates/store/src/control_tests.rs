use super::*;
use crate::tests::Vault;
use secrecy::SecretString;
use std::{
    collections::BTreeMap,
    io,
    process::Command,
    time::{Duration, Instant},
};

type Test = Result<(), Box<dyn std::error::Error>>;

fn snapshot(root: &Path) -> io::Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        if path.is_dir() {
            files.insert(path.clone(), vec![]);
            files.extend(snapshot(&path)?);
        } else if path.extension().is_some_and(|s| s == "lock")
            || path.file_name().is_some_and(|s| s == "state.db-shm")
        {
            // Windows enforces existing byte-range locks against reads.
            let meta = fs::metadata(&path)?;
            files.insert(
                path,
                format!("{} {:?}", meta.len(), meta.modified()?).into_bytes(),
            );
        } else {
            files.insert(path.clone(), fs::read(path)?);
        }
    }
    Ok(files)
}

#[test]
#[cfg(unix)]
fn inherited_descriptor_cannot_extend_a_finished_catalog_lock() -> Test {
    let root = tempfile::tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(root.path(), &vault)?;
    let inherited = store._lock.0.try_clone()?;
    assert!(matches!(
        Store::open_in(root.path(), &vault),
        Err(StoreError::Busy)
    ));
    drop(store);
    let _next = Store::open_in(root.path(), &vault)?;
    drop(inherited);
    Ok(())
}

#[test]
fn detaching_releases_only_the_store_lock() -> Test {
    fn owned<T: Send + 'static>(_: &T) {}
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let vault = Vault::default();
    let store = Store::open_in(root, &vault)?;
    let first = store.create_session()?;
    let second = store.create_session()?;
    let mut controller = store.control(&first)?;
    owned(&controller);
    controller.append(b"one")?;
    let mut next = Store::open_in(root, &vault)?;
    assert!(matches!(next.journal(&first), Err(StoreError::Busy)));
    assert!(matches!(next.control(&first), Err(StoreError::Busy)));
    let mut other = Store::open_in(root, &vault)?.control(&second)?;
    other.append(b"two")?;
    controller.append(b"three")?;
    assert_eq!(
        Store::observe(root, &vault, &first)?,
        [b"one".to_vec(), b"three".to_vec()]
    );
    assert_eq!(Store::observe(root, &vault, &second)?, [b"two".to_vec()]);
    drop(controller);
    let mut store = Store::open_in(root, &vault)?;
    store.journal(&first)?.append(b"four")?;
    assert_eq!(store.control(&first)?.records().len(), 3);
    Ok(())
}

#[test]
fn observes_live_borrowed_journal_without_modifying_any_files() -> Test {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("state #1 %3F");
    let vault = Vault::default();
    let mut store = Store::open_in(&root, &vault)?;
    let id = store.create_session()?;
    let mut writer = store.journal(&id)?;
    writer.append(b"first")?;
    let before = snapshot(&root)?;
    assert_eq!(Store::observe(&root, &vault, &id)?, [b"first".to_vec()]);
    assert_eq!(before, snapshot(&root)?);
    writer.append(b"second")?;
    assert_eq!(Store::observe(&root, &vault, &id)?, writer.records());
    drop(writer);
    drop(store);
    let orphan = root
        .join("sessions")
        .join(format!("{}.log", cipher::random_id()?));
    fs::write(&orphan, b"orphan")?;
    let before = snapshot(&root)?;
    assert_eq!(Store::observe(&root, &vault, &id)?.len(), 2);
    assert_eq!(before, snapshot(&root)?);
    Ok(())
}

#[test]
fn watch_never_creates_a_store_or_replaces_a_missing_key_or_repairs_corruption() -> Test {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("absent");
    let vault = Vault::default();
    let unknown = cipher::random_id()?;
    assert!(matches!(
        Store::observe(&root, &vault, &unknown),
        Err(StoreError::Missing)
    ));
    assert!(!root.exists());
    let mut store = Store::open_in(&root, &vault)?;
    let id = store.create_session()?;
    store.journal(&id)?.append(b"protected")?;
    assert!(matches!(store.control(&unknown), Err(StoreError::Missing)));
    let before = snapshot(&root)?;
    for bad in ["../bad", &unknown] {
        assert!(matches!(
            Store::observe(&root, &vault, bad),
            Err(StoreError::Missing)
        ));
    }
    let missing = Vault::default();
    assert!(matches!(
        Store::observe(&root, &missing, &id),
        Err(StoreError::Credential)
    ));
    assert!(missing.0.lock().map_err(|_| "lock")?.is_empty());
    assert_eq!(before, snapshot(&root)?);
    let path = root.join("sessions").join(format!("{id}.log"));
    let mut broken = fs::read(&path)?;
    broken[0] ^= 1;
    fs::write(&path, &broken)?;
    assert!(matches!(
        Store::observe(&root, &vault, &id),
        Err(StoreError::Corrupt)
    ));
    assert_eq!(fs::read(path)?, broken);
    Ok(())
}

#[test]
fn watch_never_migrates_or_creates_a_key_for_an_empty_catalog() -> Test {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let vault = Vault::default();
    let id = cipher::random_id()?;
    let path = root.join("state.db");
    fs::create_dir(root.join("sessions"))?;
    File::create_new(root.join("sessions").join(format!("{id}.log")))?;
    let db = Connection::open(&path)?;
    db.execute_batch(include_str!("database/001.sql"))?;
    db.execute_batch("PRAGMA user_version=1")?;
    db.execute("INSERT INTO session(id) VALUES (?1)", [&id])?;
    drop(db);
    for migrate in [false, true] {
        if migrate {
            drop(database::open(&path)?);
        }
        let before = snapshot(root)?;
        assert!(Store::observe(root, &vault, &id).is_err());
        assert!(vault.0.lock().map_err(|_| "lock")?.is_empty());
        assert_eq!(before, snapshot(root)?);
    }
    Ok(())
}

#[test]
fn polling_observes_complete_frames_while_other_sessions_start() -> Test {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let vault = Vault::default();
    let store = Store::open_in(root, &vault)?;
    let id = store.create_session()?;
    let mut writer = store.control(&id)?;
    std::thread::scope(|scope| -> Test {
        let other = scope.spawn(|| -> Result<(), StoreError> {
            for _ in 0..4 {
                let store = Store::open_in(root, &vault)?;
                let session = store.create_session()?;
                store.control(&session)?.append(b"unrelated")?;
            }
            Ok(())
        });
        for counter in 0..8 {
            let mut during = None;
            writer.append_with(&[counter], || {
                during = Some(Store::observe(root, &vault, &id));
            })?;
            assert_eq!(
                during.ok_or("no observation")??,
                &writer.records()[..counter as usize]
            );
            assert_eq!(Store::observe(root, &vault, &id)?, writer.records());
        }
        other.join().map_err(|_| "other controller failed")??;
        Ok(())
    })
}

#[test]
fn copied_observer_metadata_cannot_reveal_another_projects_session() -> Test {
    let tmp = tempfile::tempdir()?;
    let a = tmp.path().join("one");
    let b = tmp.path().join("two");
    let vault = Vault::default();
    let store = Store::open_in(&a, &vault)?;
    let id = store.create_session()?;
    store.control(&id)?.append(b"project one")?;
    drop(Store::open_in(&b, &vault)?);
    for suffix in ["watch", "log"] {
        let item = format!("sessions/{id}.{suffix}");
        fs::copy(a.join(&item), b.join(&item))?;
    }
    assert!(matches!(
        Store::observe(&b, &vault, &id),
        Err(StoreError::Corrupt)
    ));
    Ok(())
}

#[test]
fn authenticate_observer_metadata_before_repairing_a_torn_log() -> Test {
    use std::io::Write;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let vault = Vault::default();
    let store = Store::open_in(root, &vault)?;
    let id = store.create_session()?;
    let dir = root.join("sessions");
    let marker = dir.join(format!("{id}.watch"));
    let path = dir.join(format!("{id}.log"));
    // Sessions created by an older release gain the marker on first control.
    fs::remove_file(&marker)?;
    assert!(Store::observe(root, &vault, &id).is_err());
    assert!(!marker.exists());
    store.control(&id)?.append(b"first")?;
    assert_eq!(Store::observe(root, &vault, &id)?, [b"first".to_vec()]);
    OpenOptions::new()
        .append(true)
        .open(&path)?
        .write_all(b"partial")?;
    let before = fs::read(&path)?;
    let mut bytes = fs::read(&marker)?;
    let last = bytes.last_mut().ok_or("empty marker")?;
    *last ^= 1;
    fs::write(marker, bytes)?;
    assert!(matches!(
        Store::observe(root, &vault, &id),
        Err(StoreError::Corrupt)
    ));
    assert!(matches!(
        Store::open_in(root, &vault)?.control(&id),
        Err(StoreError::Corrupt)
    ));
    assert_eq!(fs::read(path)?, before);
    Ok(())
}

#[test]
fn watch_live_torn_tail_and_take_over_immediately_after_kill() -> Test {
    const ROOT: &str = "IEVOLVE_CONTROLLER_TEST_ROOT";
    const SESSION: &str = "IEVOLVE_CONTROLLER_TEST_ID";
    const KEY_ID: &str = "0123456789abcdef0123456789abcdef";
    let vault = Vault::default();
    vault.save(
        &format!("storage-{KEY_ID}"),
        &SecretString::from("ab".repeat(32)),
    )?;
    if let Some(expected) = std::env::var_os(ROOT) {
        let root = std::env::current_dir()?.canonicalize()?;
        assert_eq!(root, Path::new(&expected).canonicalize()?);
        let id = std::env::var(SESSION)?;
        let mut writer = Store::open_in(&root, &vault)?.control(&id)?;
        writer.append(b"committed")?;
        writer.append_with(b"incomplete", || {
            File::create_new("ready").unwrap_or_else(|e| panic!("marker: {e}"));
            std::thread::sleep(Duration::from_secs(30));
        })?;
        return Err("expected controller to be killed".into());
    }
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let db = database::open(&root.join("state.db"))?;
    db.execute(
        "INSERT INTO store_key(singleton,id) VALUES (1,?1)",
        [KEY_ID],
    )?;
    drop(db);
    let id = Store::open_in(root, &vault)?.create_session()?;
    let mut child = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "control_tests::watch_live_torn_tail_and_take_over_immediately_after_kill",
        ])
        .current_dir(root)
        .env(ROOT, root)
        .env(SESSION, &id)
        .spawn()?;
    let check = (|| -> Test {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !root.join("ready").try_exists()? {
            if child.try_wait()?.is_some() || Instant::now() >= deadline {
                return Err("writer failed to reach a torn frame".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let path = root.join("sessions").join(format!("{id}.log"));
        let torn = fs::read(&path)?;
        if Store::observe(root, &vault, &id)? != [b"committed".to_vec()]
            || !matches!(
                Store::open_in(root, &vault)?.control(&id),
                Err(StoreError::Busy)
            )
            || fs::read(&path)? != torn
        {
            return Err("unsafe concurrent session access".into());
        }
        Ok(())
    })();
    if child.try_wait()?.is_none() {
        child.kill()?;
    }
    let killed = child.wait()?;
    check?;
    assert!(!killed.success());
    // No sleeps, retry loop, stale-file deletion or other coordination.
    let mut next = Store::open_in(root, &vault)?.control(&id)?;
    assert_eq!(next.records(), [b"committed".to_vec()]);
    next.append(b"after takeover")?;
    assert_eq!(Store::observe(root, &vault, &id)?, next.records());
    Ok(())
}
