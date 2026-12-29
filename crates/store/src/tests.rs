use super::*;

mod expiry;
#[cfg(feature = "learning")]
pub(crate) mod interrupt;
use crate::credentials::CredentialError;
use secrecy::{ExposeSecret, SecretString};
use std::{collections::HashMap, sync::Mutex};

#[derive(Default)]
pub(crate) struct Vault(pub(crate) Mutex<HashMap<String, SecretString>>);

impl Credentials for Vault {
    fn get(&self, name: &str) -> Result<SecretString, CredentialError> {
        self.0
            .lock()
            .map_err(|_| CredentialError::Unavailable)?
            .get(name)
            .cloned()
            .ok_or(CredentialError::Missing)
    }
    fn save(&self, name: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.0
            .lock()
            .map_err(|_| CredentialError::Unavailable)?
            .insert(name.to_owned(), secret.clone());
        Ok(())
    }
}

type Test = Result<(), Box<dyn std::error::Error>>;

#[test]
fn credential_stays_in_vault_and_cannot_be_replaced_on_loss() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    assert!(matches!(
        Store::open_in(dir.path(), &vault),
        Err(StoreError::Busy)
    ));
    let id = store.create_session()?;
    drop(store);
    let empty = Vault::default();
    assert!(matches!(
        Store::open_in(dir.path(), &empty),
        Err(StoreError::Credential)
    ));
    assert!(empty.0.lock().map_err(|_| "lock")?.is_empty());
    let data = std::fs::read(dir.path().join("state.db"))?;
    let credentials = vault.0.lock().map_err(|_| "lock")?;
    assert_eq!(credentials.len(), 1);
    let key = credentials
        .values()
        .next()
        .ok_or("missing key")?
        .expose_secret();
    assert!(
        !data
            .windows(key.len())
            .any(|window| window == key.as_bytes())
    );
    drop(credentials);
    let reopened = Store::open_in(dir.path(), &vault)?;
    assert!(
        reopened
            .db
            .query_row("SELECT id FROM session", [], |row| row.get::<_, String>(0))?
            == id
    );
    Ok(())
}

#[test]
fn authenticated_payload_is_bound_to_context_and_uses_fresh_nonces() -> Test {
    let cipher = Cipher::new(&[1; 32]);
    let a = cipher.seal(b"one", b"private")?;
    let b = cipher.seal(b"one", b"private")?;
    assert_ne!(a, b);
    assert_eq!(cipher.open(b"one", &a)?, b"private");
    assert!(cipher.open(b"two", &a).is_err());
    assert!(cipher.open(b"one", &a[..20]).is_err());
    Ok(())
}

#[test]
fn killed_writer_preserves_the_last_complete_record() -> Test {
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    const WRITER: &str = "IEVOLVE_TEST_JOURNAL_WRITER";
    let cipher = Cipher::new(&[9; 32]);
    if let Some(expected) = std::env::var_os(WRITER) {
        assert_eq!(
            std::env::current_dir()?.canonicalize()?,
            Path::new(&expected).canonicalize()?
        );
        let file = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open("data.log")?;
        let mut writer = journal::Journal::load(file, &cipher, "session")?;
        writer.append(b"committed")?;
        writer.append_with(b"unfinished", || {
            File::create_new("header-written").unwrap_or_else(|e| panic!("marker: {e}"));
            std::thread::sleep(Duration::from_secs(30));
        })?;
        return Err("writer should have been killed".into());
    }
    let dir = tempfile::tempdir()?;
    let mut child = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "tests::killed_writer_preserves_the_last_complete_record",
        ])
        .current_dir(dir.path())
        .env(WRITER, dir.path())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let marker = dir.path().join("header-written");
    while !marker.exists() && Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            return Err(format!("early writer exit {status}").into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    child.kill()?;
    assert!(!child.wait()?.success());
    assert!(marker.exists());
    let path = dir.path().join("data.log");
    let open = || File::options().read(true).write(true).open(&path);
    let mut journal = journal::Journal::load(open()?, &cipher, "session")?;
    assert_eq!(journal.records(), [b"committed".to_vec()]);
    journal.append(b"next")?;
    drop(journal);
    assert_eq!(
        journal::Journal::load(open()?, &cipher, "session")?.records(),
        [b"committed".to_vec(), b"next".to_vec()]
    );
    Ok(())
}

#[test]
fn session_round_trip_cleanup_and_missing_catalog() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut store = Store::open_in(root, &vault)?;
    let id = store.create_session()?;
    store.journal(&id)?.append(b"private conversation")?;
    assert!(store.journal("../untrusted").is_err());
    let sessions = root.join("sessions");
    let orphan = sessions.join(format!("{}.log", cipher::random_id()?));
    let tmp = sessions.join(".journal-0123456789abcdef");
    let unrelated = sessions.join("other.log");
    for path in [&orphan, &tmp, &unrelated] {
        File::create_new(path)?;
    }
    drop(store);
    let mut store = Store::open_in(root, &vault)?;
    assert_eq!(
        store.journal(&id)?.records(),
        [b"private conversation".to_vec()]
    );
    assert!(!orphan.exists() && !tmp.exists() && unrelated.exists());
    drop(store);
    fs::rename(root.join("state.db"), root.join("detached"))?;
    assert!(matches!(
        Store::open_in(root, &vault),
        Err(StoreError::Corrupt)
    ));
    assert!(sessions.join(format!("{id}.log")).exists());
    Ok(())
}
