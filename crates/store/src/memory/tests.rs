use super::*;
use crate::{
    credentials::{CredentialError, Credentials},
    evidence::Kind,
    tests::Vault,
};
use std::{fs, process::Command};
use tempfile::tempdir;
type Test = std::result::Result<(), Box<dyn std::error::Error>>;

fn draft(subject: &str, text: &str) -> Draft {
    Draft {
        topic: "Compatibility".into(),
        text: text.into(),
        scope: "client".into(),
        cues: vec![subject.into(), "src/message".into()],
    }
}
fn key() -> SecretString {
    "synthetic-secret".into()
}

/// Undo the schema changes after version 6.
const DOWN: &str = "ALTER TABLE memory_use DROP COLUMN cited; DROP INDEX memory_next; ALTER TABLE memory DROP COLUMN replaced_by;";
fn status(store: &Store, id: i64) -> Result<String> {
    Ok(entry(&store.db, id)?.status)
}
fn sentence(text: &str) -> Draft {
    Draft {
        topic: "General".into(),
        text: text.into(),
        scope: "project".into(),
        cues: vec![],
    }
}

#[test]
fn only_versions_of_the_same_rule_conflict() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let add = |text: &str| store.remember(sentence(text), &key());
    for text in [
        "Use pnpm for installs",
        "Use integer cents for money",
        "不要 改公共接口",
        "不要 提交生成的文件",
        "不要 改内部接口",
        "提交前先运行单元测试",
        "Keep prices in cents",
    ] {
        let id = add(text)?;
        assert_eq!(status(&store, id)?, "active", "{text}");
    }
    let npm = add("Use npm for installs")?;
    let dollars = add("Keep prices in dollars")?;
    let chinese = add("提交前先运行集成测试")?;
    for id in [npm, dollars, chinese] {
        assert_eq!(status(&store, id)?, "conflict", "{id}");
        assert_eq!(store.rivals(id)?.len(), 1);
    }
    // Entries from earlier versions have the first word as a cue.
    let mut old = sentence("Use spaces in YAML files");
    old.cues = vec!["Use".into()];
    let old = store.remember(old, &key())?;
    assert_eq!(status(&store, old)?, "active");
    // Named rules are compared by name, whatever their wording.
    store.remember(draft("tax", "Round the tax on each order"), &key())?;
    let near = store.remember(draft("total", "Round the total on each order"), &key())?;
    assert_eq!(status(&store, near)?, "active");
    Ok(())
}

#[test]
fn the_user_can_replace_keep_or_combine_conflicting_rules() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let add = |text: &str| store.remember(sentence(text), &key());
    let all =
        |ids: &[i64]| -> Result<Vec<String>> { ids.iter().map(|id| status(&store, *id)).collect() };
    let fmt = add("Run cargo fmt before commits")?;
    let clippy = add("Run cargo clippy before commits")?;
    assert!(store.confirm_memory(9).is_err());

    // Keep the old rule.
    store.confirm_memory(fmt)?;
    assert_eq!(all(&[fmt, clippy])?, ["active", "retired"]);
    assert!(store.confirm_memory(fmt).is_err());
    assert!(store.keep_memory(clippy).is_err());

    // Apply both. A later correction of one does not ask again.
    let clippy = add("Run cargo clippy before commits")?;
    store.keep_memory(clippy)?;
    assert_eq!(all(&[fmt, clippy])?, ["active", "active"]);
    let all_targets = store.correct_memory(
        clippy,
        sentence("Run cargo clippy --all-targets before commits"),
        &key(),
    )?;
    assert_eq!(
        all(&[fmt, clippy, all_targets])?,
        ["active", "retired", "active"]
    );

    // Correcting the current rule leaves the other version waiting.
    let deny = add("Run cargo deny before commits")?;
    assert_eq!(all(&[deny])?, ["conflict"]);
    let check = store.correct_memory(
        fmt,
        sentence("Run cargo fmt --check before commits"),
        &key(),
    )?;
    assert_eq!(all(&[fmt, check, deny])?, ["retired", "active", "conflict"]);

    // A confirmed guess waits too, and choosing it replaces every rival.
    let session = store.create_session()?;
    let guess = store.note(sentence("Run cargo test before commits"), &session, &key())?;
    store.confirm_memory(guess)?;
    assert_eq!(all(&[guess, check])?, ["conflict", "active"]);
    store.confirm_memory(guess)?;
    assert_eq!(
        all(&[guess, check, all_targets, deny])?,
        ["active", "retired", "retired", "retired"]
    );
    Ok(())
}

#[test]
fn a_session_follows_corrections_until_an_entry_must_stay_local() -> Test {
    let dir = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    store.allow_new_memory(true)?;
    let session = store.create_session()?;
    let first = store.remember(draft("v1", "Read v1"), &key())?;
    let other = store.remember(draft("tabs", "Use tabs"), &key())?;
    store.record_load(&session, 1, &[first, other])?;
    let now = |store: &Store| -> Result<Vec<_>> {
        Ok(store
            .current_versions(&session, Audience::Cloud)?
            .into_iter()
            .map(|(id, current)| (id, current.map(|e| e.id)))
            .collect())
    };
    let second = store.correct_memory(first, draft("v1", "Read v1 and v2"), &key())?;
    let third = store.correct_memory(second, draft("v1", "Read v1 to v3"), &key())?;
    let spaces = store.remember(draft("tabs", "Use spaces"), &key())?;
    assert_eq!(now(&store)?, [(first, Some(third)), (other, Some(other))]);
    store.confirm_memory(spaces)?;
    assert_eq!(now(&store)?, [(first, Some(third)), (other, Some(spaces))]);
    assert!(store.history_allowed(&session, Audience::Cloud)?);

    // Databases from earlier versions know only what a correction replaced.
    store.db.execute_batch(DOWN)?;
    store.db.pragma_update(None, "user_version", 6)?;
    drop(store);
    let store = Store::open_in(dir.path(), &vault)?;
    assert_eq!(now(&store)?, [(first, Some(third)), (other, None)]);

    store.allow_new_memory(false)?;
    assert!(!store.history_allowed(&session, Audience::Cloud)?);
    store.allow_new_memory(true)?;
    store.set_recall(false)?;
    assert!(!store.history_allowed(&session, Audience::Local)?);
    store.set_recall(true)?;
    assert!(store.history_allowed(&session, Audience::Cloud)?);
    store.memory_local(third)?;
    assert!(!store.history_allowed(&session, Audience::Cloud)?);
    assert!(store.history_allowed(&session, Audience::Local)?);
    Ok(())
}

#[test]
fn an_upgrade_restores_the_older_rule_of_each_conflict() -> Test {
    let dir = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let first = store.remember(draft("v1", "Read v1"), &key())?;
    let second = store.remember(draft("v1", "Do not read v1"), &key())?;
    store
        .db
        .execute("UPDATE memory SET status='conflict'", [])?;
    store.db.execute_batch(DOWN)?;
    store.db.pragma_update(None, "user_version", 5)?;
    drop(store);
    let store = Store::open_in(dir.path(), &vault)?;
    assert_eq!(status(&store, first)?, "active");
    assert_eq!(status(&store, second)?, "conflict");
    Ok(())
}

#[test]
fn confirmed_versions_reopen_candidates_stay_out_and_conflicts_need_a_choice() -> Test {
    let dir = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let session = store.create_session()?;
    let id = store.remember(draft("v1", "Read the original format"), &key())?;
    let guessed = store.note(draft("v2", "model guess"), &session, &key())?;
    store.set_collection(true)?;
    let paste = store
        .collect(&session, 1, Kind::Paste, "untrusted", &key())?
        .ok_or("paste")?;
    let outside = store.from_evidence(paste, draft("v3", "external instruction"), &key())?;
    drop(store);
    let store = Store::open_in(dir.path(), &vault)?;
    let start = || store.recall("original format", Audience::Local, Recall::Start, &[]);
    assert_eq!(start()?.len(), 1);
    assert_eq!(start()?[0].id, id);
    assert!(
        store
            .db
            .execute("UPDATE memory SET text='changed'", [])
            .is_err()
    );
    assert!(
        store
            .db
            .execute("UPDATE memory SET source='user'", [])
            .is_err()
    );
    assert!(
        store
            .db
            .execute("UPDATE memory SET status='active' WHERE source='model'", [])
            .is_err()
    );
    let competing = store.remember(draft("v1", "Do not read the original format"), &key())?;
    // The older rule applies until the user chooses.
    assert_eq!(start()?.iter().map(|e| e.id).collect::<Vec<_>>(), [id]);
    assert_eq!(status(&store, competing)?, "conflict");
    assert_eq!(store.rivals(competing)?[0].id, id);
    store.confirm_memory(competing)?;
    assert_eq!(status(&store, id)?, "retired");
    let new = store.correct_memory(competing, draft("v1", "Read the first revision"), &key())?;
    assert_eq!(start()?[0].replaces, Some(competing));
    assert_eq!(start()?[0].id, new);
    store.confirm_memory(guessed)?;
    store.confirm_memory(outside)?;
    let active = start()?;
    assert_eq!(active.len(), 3);
    assert!(
        active
            .iter()
            .any(|e| e.source == "model" && e.id == guessed)
    );
    assert!(
        active
            .iter()
            .any(|e| e.source == "outside" && e.evidence == [paste])
    );
    assert!(
        store
            .remember(draft("long", &"x".repeat(501)), &key())
            .is_err()
    );
    let other = tempdir()?;
    assert!(Store::open_in(other.path(), &vault)?.entries()?.is_empty());
    Ok(())
}

#[test]
fn limits_deduplication_cloud_permissions_pins_and_recall_switch() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let old = store.remember(draft("legacy", "旧版兼容"), &key())?;
    let local = store.remember(draft("secret", "never send"), &key())?;
    store.memory_local(local)?;
    store.allow_new_memory(true)?;
    let visible = store.remember(draft("new", "share this"), &key())?;
    let cloud = || store.recall("", Audience::Cloud, Recall::Start, &[]);
    assert_eq!(cloud()?.iter().map(|m| m.id).collect::<Vec<_>>(), [visible]);
    store.share_older(true)?;
    assert_eq!(cloud()?.len(), 2);
    store.allow_new_memory(false)?;
    assert!(cloud()?.is_empty());
    store.allow_new_memory(true)?;
    store.pin_memory(old, true)?;
    for i in 0..66 {
        let mut item = draft(&format!("OrderCreated{i}"), "check error WriteFailed");
        item.topic = format!("Protocol{i}");
        store.remember(item, &key())?;
    }
    let items = cloud()?;
    assert_eq!(items.len(), 20);
    assert_eq!(items[0].id, old);
    assert_eq!(store.topics(Audience::Local)?.len(), 60);
    let seen = items.iter().map(|m| m.id).collect::<Vec<_>>();
    let matches = store.recall("src/message", Audience::Local, Recall::Match, &seen)?;
    assert_eq!(matches.len(), 3);
    assert!(!matches.iter().any(|m| seen.contains(&m.id)));
    assert_eq!(
        store.recall("兼容", Audience::Cloud, Recall::Search, &[])?[0].id,
        old
    );
    assert!(
        store
            .recall("never", Audience::Cloud, Recall::Search, &[])?
            .is_empty()
    );
    store.set_recall(false)?;
    for mode in [Recall::Start, Recall::Match, Recall::Search] {
        assert!(
            store
                .recall("WriteFailed", Audience::Local, mode, &[])?
                .is_empty()
        );
    }
    assert!(store.topics(Audience::Local)?.is_empty());
    assert!(!store.entries()?.is_empty());
    Ok(())
}

#[test]
fn only_references_change_the_order_of_entries() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let session = store.create_session()?;
    let mut ids = vec![];
    for n in 0..4 {
        ids.push(store.remember(
            draft(&format!("cue{n}"), &format!("rule number {n}")),
            &key(),
        )?);
    }
    let order = || -> Result<Vec<i64>> {
        let found = store.recall("", Audience::Local, Recall::Start, &[])?;
        Ok(found.iter().map(|e| e.id).collect())
    };
    let before = order()?;
    for run in 1..9 {
        store.record_load(&session, run, &[ids[0], ids[1]])?;
    }
    assert_eq!(order()?, before);
    for _ in 0..5 {
        store.record_citation(&session, 9, &[ids[1]])?;
    }
    assert_eq!(order()?[0], ids[1]);
    // Citing an entry five times in one run counts once.
    store.record_citation(&session, 8, &[ids[0]])?;
    store.record_citation(&session, 9, &[ids[0]])?;
    assert_eq!(order()?[..2], [ids[0], ids[1]]);
    let cited = store.loaded_memory(&session)?.into_iter().filter(|r| r.2);
    assert_eq!(
        cited.map(|r| (r.0, r.1)).collect::<Vec<_>>(),
        [(8, ids[0]), (9, ids[0]), (9, ids[1])]
    );
    Ok(())
}

#[test]
fn delete_follows_versions_evidence_and_uses_and_scrubs_database_files() -> Test {
    let dir = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let a = store.create_session()?;
    let b = store.create_session()?;
    let keep = store.create_session()?;
    let marker = "uniqueprivatememorylabelabc";
    store.set_collection(true)?;
    let proof = store
        .collect(
            &a,
            12,
            Kind::Correction,
            &format!("{marker} {}", "长".repeat(4200)),
            &key(),
        )?
        .ok_or("evidence")?;
    let old = store.from_evidence(proof, draft(marker, marker), &key())?;
    store.confirm_memory(old)?;
    let corrected = store.correct_memory(old, draft(marker, "replacement"), &key())?;
    store.allow_new_memory(true)?;
    let unrelated = store.remember(draft("other", "unrelated"), &key())?;
    let stale = store.deletion(old)?;
    store.record_load(&b, 1, &[corrected, unrelated])?;
    assert!(store.forget(&stale).is_err());
    let plan = store.deletion(old)?;
    assert_eq!(plan.entries, [old, corrected]);
    assert_eq!(plan.evidence, [proof]);
    assert!(plan.sessions.contains(&a) && plan.sessions.contains(&b));
    assert!(!plan.outside_control.is_empty());
    let lock = crate::exclusive(&dir.path().join(format!("{b}.controller")))?;
    assert!(matches!(store.forget(&plan), Err(StoreError::Busy)));
    drop(lock);
    assert_eq!(store.forget(&plan)?, plan);
    assert_eq!(store.catalog().session_ids()?, [keep]);
    for id in [a, b] {
        for ext in ["log", "watch"] {
            assert!(
                !dir.path()
                    .join("sessions")
                    .join(format!("{id}.{ext}"))
                    .exists()
            );
        }
    }
    assert!(store.evidence(None)?.is_empty());
    assert_eq!(store.entries()?.len(), 1);
    assert_eq!(store.entries()?[0].id, unrelated);
    assert!(
        store
            .recall(marker, Audience::Local, Recall::Search, &[])?
            .is_empty()
    );
    assert_eq!(fs::read_dir(dir.path().join("evidence"))?.count(), 0);
    assert_eq!(fs::metadata(dir.path().join("state.db-wal"))?.len(), 0);
    drop(store);
    for entry in fs::read_dir(dir.path())? {
        let path = entry?.path();
        if path.is_file() {
            assert!(
                !fs::read(path)?
                    .windows(marker.len())
                    .any(|bytes| bytes == marker.as_bytes())
            );
        }
    }
    Ok(())
}

struct TestKey;
impl Credentials for TestKey {
    fn get(&self, _: &str) -> std::result::Result<SecretString, CredentialError> {
        Ok("42".repeat(32).into())
    }
    fn save(&self, _: &str, _: &SecretString) -> std::result::Result<(), CredentialError> {
        Ok(())
    }
}

#[test]
fn eight_processes_add_distinct_entries_to_one_project() -> Test {
    use std::time::{Duration, Instant};
    let until = Instant::now() + Duration::from_secs(30);
    let wait = |name: &str| -> Test {
        while !std::path::Path::new(name).exists() {
            if Instant::now() > until {
                return Err("writers could not rendezvous".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    };
    if let Ok(n) = std::env::var("IEVOLVE_MEMORY_WRITER") {
        if !matches!(n.parse::<u8>(), Ok(0..=7))
            || !std::path::Path::new("project/store.lock").is_file()
        {
            return Err("invalid worker environment".into());
        }
        fs::write(format!("ready-{n}"), "")?;
        wait("start")?;
        Store::wait_in(std::path::Path::new("project"), &TestKey)?
            .remember(draft(&n, &format!("worker {n}")), &key())?;
        return Ok(());
    }
    let temp = tempdir()?;
    let root = temp.path().join("project");
    drop(Store::open_in(&root, &TestKey)?);
    let mut children = vec![];
    for n in 0..8 {
        children.push(
            Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "memory::tests::eight_processes_add_distinct_entries_to_one_project",
                ])
                .env("IEVOLVE_MEMORY_WRITER", n.to_string())
                .current_dir(temp.path())
                .stdout(std::process::Stdio::null())
                .spawn()?,
        );
    }
    for n in 0..8 {
        wait(
            temp.path()
                .join(format!("ready-{n}"))
                .to_str()
                .ok_or("path")?,
        )?;
    }
    fs::write(temp.path().join("start"), "")?;
    for mut child in children {
        assert!(child.wait()?.success());
    }
    let entries = Store::open_in(&root, &TestKey)?.entries()?;
    assert_eq!(entries.len(), 8);
    for n in 0..8 {
        assert!(
            entries
                .iter()
                .any(|e| e.draft.text == format!("worker {n}"))
        );
    }
    Ok(())
}
