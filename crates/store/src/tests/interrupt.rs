//! Terminate only a child blocked at a known write boundary in its own store.
use super::{Test, Vault};
use crate::{Store, StoreError, credentials::Credentials, database};
use std::{
    env,
    fs::File,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(crate) const ROOT: &str = "IEVOLVE_TEST_STORE_WRITER";
pub(crate) const STOP: &str = "IEVOLVE_TEST_STORE_STOP";

pub(crate) fn kill_writer(root: &Path, stop: &str, test: &str) -> Test {
    let mut jitter = [0u8; 1];
    if stop == "race" {
        getrandom::fill(&mut jitter).map_err(|_| StoreError::Credential)?;
    }
    let mut child = Command::new(env::current_exe()?)
        .args(["--nocapture", "--exact", test])
        .current_dir(root)
        .env(ROOT, root)
        .env(STOP, stop)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let ready = root.join("ready");
    while !ready.exists() && Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            return Err(format!("early exit at {stop}: {status}").into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    if stop == "race" && ready.exists() {
        // Release the writer only once the parent is ready to interrupt it.
        child
            .stdin
            .as_mut()
            .ok_or("missing writer pipe")?
            .write_all(&[1])?;
        std::thread::sleep(Duration::from_micros(u64::from(jitter[0]) * 8));
    }
    child.kill()?;
    assert!(!child.wait()?.success());
    assert!(ready.exists(), "writer never reached {stop}");
    Ok(())
}

thread_local! {
    pub(crate) static PAUSE_AT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn checkpoint(store: &Store, phase: &str) -> Result<(), StoreError> {
    if PAUSE_AT.with_borrow(|target| target.as_deref() == Some("race")) {
        if matches!(phase, "before-switch" | "after-enqueue") {
            store.db.cache_flush()?;
            File::create_new("ready")?;
            std::io::stdin().read_exact(&mut [0])?;
        } else if phase == "after-commit" {
            std::io::stdin().read_exact(&mut [0])?;
        }
        return Ok(());
    }
    if !PAUSE_AT.with_borrow(|target| target.as_deref() == Some(phase)) {
        return Ok(());
    }
    store.db.cache_flush()?;
    File::create_new("ready")?;
    std::io::stdin().read_exact(&mut [0])?;
    Err(StoreError::Corrupt)
}

#[test]
fn interrupted_review_enqueues() -> Test {
    reviews(4)
}

#[test]
#[ignore = "release check with 100 writer processes"]
fn release_hundred_review_enqueues() -> Test {
    reviews(100)
}

fn reviews(count: usize) -> Test {
    use crate::{
        consolidation::Quote,
        evidence::Kind,
        queue::{Control, Kind as Work},
        retrospective::Finding,
    };
    let vault = Vault::default();
    let key = "a".repeat(32);
    vault.save(&format!("storage-{key}"), &"b".repeat(64).into())?;
    if let Some(root) = env::var_os(ROOT) {
        assert_eq!(
            env::current_dir()?.canonicalize()?,
            Path::new(&root).canonicalize()?
        );
        let store = Store::open_in(Path::new(&root), &vault)?;
        PAUSE_AT.set(Some(env::var(STOP)?));
        store.schedule_review()?.ok_or("nothing to enqueue")?;
        return Err("writer should have been killed".into());
    }
    for stop in ["after-enqueue", "before-commit", "after-commit", "race"]
        .into_iter()
        .cycle()
        .take(count)
    {
        let dir = tempfile::tempdir()?;
        let db = database::open(&dir.path().join("state.db"))?;
        db.execute("INSERT INTO store_key(singleton,id) VALUES(1,?1)", [&key])?;
        drop(db);
        let store = Store::open_in(dir.path(), &vault)?;
        store.set_collection(true)?;
        store.queue_control(Control::Enable)?;
        let session = store.create_session()?;
        let text = "Use cents in cart.rs.";
        let id = store
            .collect(&session, 1, Kind::Correction, text, &"".into())?
            .ok_or("missing evidence")?;
        drop(store);
        kill_writer(
            dir.path(),
            stop,
            "tests::interrupt::interrupted_review_enqueues",
        )?;
        let store = Store::open_in(dir.path(), &vault)?;
        let pending = store.pending()?;
        if stop != "race" {
            assert_eq!(pending.len(), usize::from(stop == "after-commit"), "{stop}");
        }
        if let Some(saved) = pending.first() {
            assert!(store.review_page(saved, false)?.prompt()?.contains(text));
        }
        let job = store.schedule_review()?.ok_or("lost review")?;
        assert_eq!(job.run, session);
        assert_eq!(store.pending()?, std::slice::from_ref(&job));
        assert_eq!(store.schedule_review()?, Some(job.clone()));
        let page = store.review_page(&job, false)?;
        let stale = store.review_page(&job, false)?;
        let finding = Finding {
            cause: "Order amounts used dollars.".into(),
            quotes: vec![Quote {
                id,
                quote: text.into(),
            }],
        };
        assert!(store.save_review(page, Some(finding.clone()))?);
        assert!(!store.save_review(stale, Some(finding))?);
        drop(store);
        let store = Store::open_in(dir.path(), &vault)?;
        assert_eq!(store.reviews()?.len(), 1);
        assert!(!store.enqueue(&session, Work::Review, 2)?);
        assert!(store.schedule_review()?.is_none());
        assert!(store.pending()?.is_empty());
    }
    Ok(())
}
