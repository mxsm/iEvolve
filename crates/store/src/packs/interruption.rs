use super::{Draft, TRIAL_USES, tests::report};
use crate::{Store, StoreError, blob::digest, credentials::Credentials, database, tests::Vault};
use rusqlite::Transaction;
use std::{
    env,
    fs::File,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

type Test = Result<(), Box<dyn std::error::Error>>;
const ROOT: &str = "IEVOLVE_TEST_PACK_WRITER";
const STOP: &str = "IEVOLVE_TEST_PACK_STOP";

// The child opens only SQLite. The parent created the authenticated runs.
fn approve(tx: &Transaction<'_>, version: u32) -> Test {
    let inserted = tx.execute(
        "INSERT INTO approval(id,pack_id,version,content_sha,scope,decision,decided_by)
         SELECT 'decision-'||version,pack_id,version,content_sha,'project','approve','user'
         FROM pack_version WHERE pack_id='cart' AND version=?1",
        [version],
    )?;
    assert_eq!(inserted, 1);
    let id = format!("decision-{version}");
    tx.execute(
        "INSERT INTO approval_report(approval,run,revision,report_sha,proven,confirmed_by,confirmed_at)
         SELECT ?1,id,revision,?2,0,'user',unixepoch()
         FROM evaluation_run WHERE pack_id='cart' AND version=?3",
        (&id, digest(b"private comparison receipts"), version),
    )?;
    for task in 0..TRIAL_USES {
        tx.execute(
            "INSERT INTO pack_trial(approval,task_sha) VALUES(?1,?2)",
            (&id, digest(format!("{id}/{task}").as_bytes())),
        )?;
    }
    Ok(())
}

fn activate(tx: &Transaction<'_>, version: u32) -> Test {
    tx.execute(
        "UPDATE pack_version SET state='retired' WHERE pack_id='cart' AND state='active'",
        [],
    )?;
    tx.execute(
        "UPDATE pack_version SET state='active' WHERE pack_id='cart' AND version=?1",
        [version],
    )?;
    tx.execute(
        "UPDATE pack SET active_version=?1 WHERE id='cart'",
        [version],
    )?;
    Ok(())
}

fn kill_writer(root: &Path, stop: &str, test: &str) -> Test {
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

#[test]
fn killed_switch_keeps_version_and_decision_together() -> Test {
    if let Some(root) = env::var_os(ROOT) {
        assert_eq!(
            env::current_dir()?.canonicalize()?,
            Path::new(&root).canonicalize()?
        );
        let stop = env::var(STOP)?;
        let mut db = database::open(Path::new("state.db"))?;
        let tx = db.transaction()?;
        approve(&tx, 2)?;
        if stop != "before-switch" {
            activate(&tx, 2)?;
        }
        // Exercise WAL recovery even when the transaction fits in the page cache.
        tx.cache_flush()?;
        if stop == "after-commit" {
            tx.commit()?;
        }
        File::create_new("ready")?;
        // The parent keeps this pipe open until it kills the writer.
        std::io::stdin().read_exact(&mut [0])?;
        return Err("writer should have been killed".into());
    }

    for (stop, expected) in [
        ("before-switch", 1),
        ("before-commit", 1),
        ("after-commit", 2),
    ] {
        let dir = tempfile::tempdir()?;
        let vault = Vault::default();
        let mut store = Store::open_in(dir.path(), &vault)?;
        let draft = Draft {
            id: "cart",
            title: "Cart compatibility",
            version: 1,
            bytes: b"old",
            offer_id: None,
        };
        let old = store.save_pack(draft)?;
        let new = store.save_pack(Draft {
            version: 2,
            bytes: b"new",
            ..draft
        })?;
        report(&store, &old)?;
        report(&store, &new)?;
        let tx = store.db.transaction()?;
        approve(&tx, 1)?;
        activate(&tx, 1)?;
        tx.commit()?;
        drop(store);

        kill_writer(
            dir.path(),
            stop,
            "packs::interruption::killed_switch_keeps_version_and_decision_together",
        )?;
        let store = Store::open_in(dir.path(), &vault)?;
        let active: u32 = store.db.query_row(
            "SELECT active_version FROM pack WHERE id='cart'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(active, expected, "{stop}");
        assert_eq!(store.active_packs()?[0].version, expected);
        assert_eq!(store.approval_target("cart", active)?.uses, TRIAL_USES);
        let (body, states) = match expected {
            1 => (b"old", ["draft", "active"]),
            _ => (b"new", ["active", "retired"]),
        };
        assert_eq!(store.pack_content("cart", active)?, body);
        let versions = store.pack_versions()?;
        assert_eq!(
            versions
                .iter()
                .map(|v| v.state.as_str())
                .collect::<Vec<_>>(),
            states
        );
        let mut history = store.db.prepare(
            "SELECT version,content_sha,decision,decided_by FROM approval ORDER BY version",
        )?;
        let mut approvals = history.query([])?;
        for version in [old, new].iter().take(expected as usize) {
            let row = approvals.next()?.ok_or("missing approval")?;
            assert_eq!(row.get::<_, u32>(0)?, version.version);
            assert_eq!(row.get::<_, String>(1)?, version.content_sha);
            assert_eq!(row.get::<_, String>(2)?, "approve");
            assert_eq!(row.get::<_, String>(3)?, "user");
        }
        assert!(approvals.next()?.is_none(), "extra decision at {stop}");
    }
    Ok(())
}

thread_local! {
    static PAUSE_AT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

pub(super) fn checkpoint(store: &Store, phase: &str) -> Result<(), StoreError> {
    if PAUSE_AT.with_borrow(|target| target.as_deref() == Some("race")) {
        if phase == "before-switch" {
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
fn killed_rollback_preserves_the_selection_evidence_and_report() -> Test {
    // Both processes use the same synthetic in-memory vault. No credentials
    // need to pass through the command line, environment or a file.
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
        store.rollback_pack("cart")?;
        return Err("writer should have been killed".into());
    }

    for stop in [
        "before-switch",
        "before-commit",
        "after-commit",
        "race",
        "race",
        "race",
    ] {
        let dir = tempfile::tempdir()?;
        let db = database::open(&dir.path().join("state.db"))?;
        db.execute("INSERT INTO store_key(singleton,id) VALUES(1,?1)", [&key])?;
        drop(db);
        let store = Store::open_in(dir.path(), &vault)?;
        let (old, _) = super::tests::reviewed(&store, 1)?;
        super::tests::grant(&store, &old, true)?;
        let (new, source) = super::tests::reviewed(&store, 2)?;
        super::tests::grant(&store, &new, false)?;
        let target = store.approval_target("cart", 2)?;
        let before = store.pack_decisions("cart")?;
        drop(store);
        kill_writer(
            dir.path(),
            stop,
            "packs::interruption::killed_rollback_preserves_the_selection_evidence_and_report",
        )?;
        let store = Store::open_in(dir.path(), &vault)?;
        let active = store.active_packs()?;
        assert_eq!(active.len(), 1);
        let committed = if stop == "race" {
            active[0].version == 1
        } else {
            stop == "after-commit"
        };
        let expected = if committed { 1 } else { 2 };
        assert_eq!(active[0].version, expected);
        assert_eq!(active[0].state, if committed { "active" } else { "canary" });
        let history = store.pack_decisions("cart")?;
        assert_eq!(history.len(), before.len() + usize::from(committed));
        assert!(history.starts_with(&before));
        let decision = history.last().ok_or("missing decision")?;
        assert_eq!(decision.selected, Some(expected));
        assert_eq!(
            decision.action,
            if committed { "rollback" } else { "approve" }
        );
        assert_eq!(decision.approval_id, target.decision);
        assert_eq!(decision.report, Some(target.run));
        assert_eq!(decision.report_revision, Some(target.revision));
        assert_eq!(decision.actor, "user");
        assert_eq!(decision.review, new.review_id);
        assert!(decision.evidence.contains(&source));
        assert_eq!(
            store.evaluation_run(target.run)?.content_sha,
            new.content_sha
        );
        assert!(store.pinned_pack("cart", 2, &new.content_sha)?.is_some());
    }
    Ok(())
}
