use super::*;
use crate::{
    credentials::{CredentialError, Credentials},
    evidence::Kind as Collected,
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
const DOWN: &str = "
DROP TABLE memory_selection;
    ALTER TABLE session DROP COLUMN journal_since;
DROP TRIGGER withdraw_pack_source;
DROP TABLE pack_withdrawal;
DROP TABLE pack_use;
DROP TABLE pack_decision_import;
DROP TABLE pack_decision;
DROP TRIGGER supersede_approval;
DROP TRIGGER revise_approval;
DROP TRIGGER remove_approval_report;
DROP TABLE pack_trial;
DROP TABLE approval_report;
DROP TRIGGER evaluation_withdraw;
DROP TABLE evaluation_run_task;
DROP TABLE evaluation_run;
DROP TABLE evaluation_usage;
DROP TRIGGER evaluation_bind_family;
DROP TABLE evaluation_family;
DROP TRIGGER pack_evidence_split;
DROP TRIGGER memory_evidence_split;
DROP TRIGGER memory_origin_split;
DROP TRIGGER session_split_fixed;
ALTER TABLE session DROP COLUMN evaluation_split;
DROP TABLE evaluation;
DROP TABLE evaluation_split;
DROP TABLE pack_evidence;
DROP TABLE approval;
DROP TABLE pack_version;
DROP TABLE pack;
ALTER TABLE memory DROP COLUMN kind;
ALTER TABLE memory DROP COLUMN exceptions;
ALTER TABLE memory DROP COLUMN proof;
ALTER TABLE memory DROP COLUMN until;
ALTER TABLE memory DROP COLUMN due;
ALTER TABLE memory DROP COLUMN place;
ALTER TABLE memory DROP COLUMN reminded;
ALTER TABLE memory DROP COLUMN confirmed_at;
ALTER TABLE memory DROP COLUMN checked;
ALTER TABLE memory DROP COLUMN doubt;
DROP TRIGGER evidence_guard;
DROP TABLE agent_file;
ALTER TABLE evidence_consent DROP COLUMN edits;
ALTER TABLE session DROP COLUMN erased;
ALTER TABLE memory_use DROP COLUMN cited;
DROP INDEX memory_next;
ALTER TABLE memory DROP COLUMN replaced_by;";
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
    assert!(store.confirm_memory(clippy).is_err());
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
fn details_limit_when_an_entry_applies_and_only_a_search_finds_the_rest() -> Test {
    let dir = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let add = |text: &str| store.remember(sentence(text), &key());
    let set = |id, change: &dyn Fn(&mut Details)| -> Result<i64> {
        let mut details = entry(&store.db, id)?.details;
        change(&mut details);
        store.set_details(id, details, &key())
    };
    let found = |text: &str, mode| -> Result<Vec<i64>> {
        let found = store.recall(text, Audience::Local, mode, &[])?;
        Ok(found.iter().map(|e| e.id).collect())
    };
    let day = |days: i64| -> Result<String> {
        let sql = "SELECT date('now','localtime',?1)";
        Ok(store
            .db
            .query_row(sql, [format!("{days} days")], |r| r.get(0))?)
    };
    let (yesterday, today, tomorrow) = (day(-1)?, day(0)?, day(1)?);

    let plain = add("Old readers must understand new messages")?;
    let item = entry(&store.db, plain)?;
    assert_eq!(item.details, Details::default());
    assert_eq!(item.known, format!("confirmed by the user on {today}"));
    set(plain, &|d| {
        d.kind = Some(Kind::Rule);
        d.exceptions = Some("Clients released before synthetic-secret zebra support".into());
        d.until = Some(today.clone());
    })?;
    let item = entry(&store.db, plain)?;
    assert_eq!((item.state, item.details.kind), (None, Some(Kind::Rule)));
    assert!(
        item.details
            .exceptions
            .is_some_and(|t| t.contains("[REDACTED] zebra"))
    );
    assert_eq!(found("zebra", Recall::Search)?, [plain]);
    assert_eq!(found("", Recall::Start)?, [plain]);

    // An expired entry leaves automatic recall, but not a search.
    set(plain, &|d| d.until = Some(yesterday.clone()))?;
    assert_eq!(entry(&store.db, plain)?.state, Some(State::Expired));
    assert!(found("", Recall::Start)?.is_empty() && store.topics(Audience::Local)?.is_empty());
    assert_eq!(found("zebra", Recall::Search)?, [plain]);
    assert!(store.usable_memory(plain, Audience::Local)?.is_none());
    assert!(store.read_memory(plain, Audience::Local)?.is_some());
    set(plain, &|d| d.until = None)?;

    // A missing file is a temporary doubt. A failed command stays one until
    // it passes or the user confirms the entry.
    set(plain, &|d| {
        d.check = Some(Proof::File("src/reader.rs".into()))
    })?;
    assert!(store.set_gone(plain, true)? && !store.set_gone(plain, true)?);
    assert_eq!(entry(&store.db, plain)?.state, Some(State::Gone));
    assert!(found("", Recall::Start)?.is_empty());
    assert!(store.set_gone(plain, false)? && found("", Recall::Start)? == [plain]);
    set(plain, &|d| {
        d.check = Some(Proof::Command("make test".into()))
    })?;
    let legacy = Proof::Command("make test".into());
    let windows = Proof::PowerShell("make test".into());
    assert_eq!(
        serde_json::to_string(&legacy)?,
        r#"{"command":"make test"}"#
    );
    assert_eq!(
        serde_json::to_string(&windows)?,
        r#"{"powershell":"make test"}"#
    );
    assert!(
        store
            .record_check(plain, &Proof::Command("make other".into()), true)
            .is_err()
    );
    assert!(store.record_check(plain, &windows, true).is_err());
    store.record_check(plain, &legacy, false)?;
    assert_eq!(entry(&store.db, plain)?.state, Some(State::Failed));
    assert!(!store.set_gone(plain, false)?);
    store.confirm_memory(plain)?;
    assert_eq!(entry(&store.db, plain)?.state, None);
    set(plain, &|d| d.check = Some(windows.clone()))?;
    assert!(store.record_check(plain, &legacy, false).is_err());
    assert_eq!(
        entry(&store.db, plain)?.details.check.as_ref(),
        Some(&windows)
    );
    store.record_check(plain, &windows, true)?;
    assert!(
        entry(&store.db, plain)?
            .known
            .ends_with(&format!("its check passed on {today}"))
    );

    // A session was told the exceptions, so they change in a new version.
    let session = store.create_session()?;
    store.record_load(&session, 1, &[plain])?;
    store.pin_memory(plain, true)?;
    assert_eq!(set(plain, &|d| d.until = Some(tomorrow.clone()))?, plain);
    let next = set(plain, &|d| {
        d.exceptions = Some("Never for the beta channel".into())
    })?;
    let item = entry(&store.db, next)?;
    assert_eq!((item.replaces, item.pinned), (Some(plain), true));
    assert_eq!(item.details.until, Some(tomorrow.clone()));
    assert!(!item.known.contains("check passed"));
    assert!(set(plain, &|_| {}).is_err());
    // A correction of the text keeps the details.
    let next = store.correct_memory(next, sentence("Old readers must accept messages"), &key())?;
    let item = entry(&store.db, next)?;
    assert_eq!(
        item.details.exceptions.as_deref(),
        Some("Never for the beta channel")
    );

    // Invalid details change nothing.
    let bad: [&dyn Fn(&mut Details); 6] = [
        &|d| d.until = Some("2027-02-30".into()),
        &|d| d.until = Some("now".into()),
        &|d| d.when = Some(When::Date("2027-01-05".into())),
        &|d| d.exceptions = Some("two\nlines".into()),
        &|d| d.check = Some(Proof::Command("echo synthetic-secret".into())),
        &|d| {
            d.check = Some(Proof::Symbol {
                name: "a b".into(),
                path: "x".into(),
            })
        },
    ];
    for change in bad {
        assert!(matches!(set(next, change), Err(StoreError::InvalidMemory)));
    }
    Ok(())
}

#[test]
fn to_dos_wait_for_their_date_or_path_and_never_conflict() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let todo = |id, when| {
        let details = Details {
            kind: Some(Kind::Todo),
            when,
            ..Details::default()
        };
        store.set_details(id, details, &key())
    };
    let day = |days: i64| -> Result<When> {
        let sql = "SELECT date('now','localtime',?1)";
        let day = store
            .db
            .query_row(sql, [format!("{days} days")], |r| r.get(0))?;
        Ok(When::Date(day))
    };
    let found = |text: &str, mode| -> Result<Vec<i64>> {
        let found = store.recall(text, Audience::Local, mode, &[])?;
        Ok(found.iter().map(|e| e.id).collect())
    };
    let due = || -> Result<Vec<i64>> { Ok(store.due_todos()?.iter().map(|e| e.id).collect()) };

    let rule = store.remember(sentence("Remove the old reader"), &key())?;
    let first = store.remember(sentence("Remove the old writer"), &key())?;
    assert_eq!(status(&store, first)?, "conflict");
    todo(first, Some(day(1)?))?;
    assert_eq!(status(&store, first)?, "active");
    assert!(due()?.is_empty());
    assert_eq!(found("", Recall::Start)?, [rule]);
    assert_eq!(found("writer", Recall::Search)?, [first]);
    todo(first, Some(day(-3)?))?;
    assert_eq!(due()?, [first]);
    assert_eq!(found("", Recall::Start)?.len(), 2);

    // Each date is shown once. Deleting the to-do also covers that session.
    let session = store.create_session()?;
    store.set_reminded(first, &session)?;
    assert!(due()?.is_empty() && store.showed_todo(&session)?);
    assert_eq!(
        reasons(&store.deletion(first)?, &[&session]),
        ["It showed the to-do"]
    );
    todo(first, Some(day(0)?))?;
    assert_eq!(due()?, [first]);
    store.set_recall(false)?;
    assert!(due()?.is_empty());
    store.set_recall(true)?;

    let place = store.remember(sentence("Split the parser"), &key())?;
    todo(place, Some(When::Path("src/parse".into())))?;
    assert!(!found("", Recall::Start)?.contains(&place));
    assert_eq!(found("open src\\parse\\mod.rs", Recall::Match)?, [place]);
    assert!(todo(place, Some(When::Path("the".into()))).is_err());
    store.finish_todo(place)?;
    assert!(store.finish_todo(place).is_err() && store.finish_todo(rule).is_err());
    assert!(found("src/parse", Recall::Match)?.is_empty());

    // A to-do that becomes a rule can disagree with one.
    store.set_details(first, Details::default(), &key())?;
    assert_eq!(status(&store, first)?, "conflict");
    Ok(())
}

#[test]
fn deletion_covers_evidence_that_repeats_the_details() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    store.set_collection(true)?;
    let session = store.create_session()?;
    let id = store.remember(sentence("Use pnpm"), &key())?;
    let details = Details {
        exceptions: Some("The quokka demo still needs npm".into()),
        ..Details::default()
    };
    store.set_details(id, details, &key())?;
    let proof = |text: &str| store.collect(&session, 1, Collected::Goal, text, &key());
    let repeated = proof("Remember: the quokka demo still needs npm.")?;
    proof("The demo needs a new title")?;
    let plan = store.deletion(id)?;
    assert_eq!(plan.evidence, Vec::from_iter(repeated));
    store.forget(&plan, false)?;
    drop(store);
    assert!(!on_disk(dir.path(), "quokka")?);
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
        .collect(&session, 1, Collected::Paste, "untrusted", &key())?
        .ok_or("paste")?;
    let outside = store.from_evidence(paste, draft("v3", "external instruction"), &key())?;
    drop(store);
    let store = Store::open_in(dir.path(), &vault)?;
    let start = || {
        store.recall(
            "Compatibility original format",
            Audience::Local,
            Recall::Start,
            &[],
        )
    };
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
    let cloud = || {
        store.recall(
            "Compatibility WriteFailed",
            Audience::Cloud,
            Recall::Start,
            &[],
        )
    };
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
        let found = store.recall("rule number", Audience::Local, Recall::Start, &[])?;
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
            Collected::Correction,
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
    assert!(store.forget(&stale, false).is_err());
    let plan = store.deletion(old)?;
    assert_eq!(plan.entries, [old, corrected]);
    assert_eq!(plan.evidence, [proof]);
    assert_eq!(
        reasons(&plan, &[&a, &b, &keep]),
        [
            "It contains evidence that is deleted",
            "It loaded the entry",
            ""
        ]
    );
    assert!(!plan.outside_control.is_empty());
    let lock = crate::exclusive(&dir.path().join(format!("{b}.controller")))?;
    assert!(matches!(store.forget(&plan, false), Err(StoreError::Busy)));
    drop(lock);
    assert_eq!(store.forget(&plan, false)?, plan);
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
    assert!(!on_disk(dir.path(), marker)?);
    Ok(())
}

fn on_disk(root: &std::path::Path, text: &str) -> std::result::Result<bool, std::io::Error> {
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        if path.is_file()
            && fs::read(path)?
                .windows(text.len())
                .any(|bytes| bytes == text.as_bytes())
        {
            return Ok(true);
        }
    }
    Ok(false)
}
fn reasons(plan: &Deletion, sessions: &[&str]) -> Vec<&'static str> {
    let find = |id: &&str| plan.sessions.iter().find(|s| s.id == **id);
    sessions
        .iter()
        .map(|id| find(id).map_or("", |s| s.reason))
        .collect()
}

#[test]
fn deletion_leaves_other_entries_and_their_evidence() -> Test {
    let dir = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    store.set_collection(true)?;
    let sessions = [
        store.create_session()?,
        store.create_session()?,
        store.create_session()?,
        store.create_session()?,
    ];
    let [cents, tabs, notes, other] = &sessions;
    let proof = |session: &str, text: &str| -> Result<i64> {
        store
            .collect(session, 1, Collected::Goal, text, &key())?
            .ok_or(StoreError::Missing)
    };
    let secret = "Indent the zebra module with tabs";
    let style = |text: &str| Draft {
        topic: "Style".into(),
        text: text.into(),
        scope: "project".into(),
        cues: vec![text.into()],
    };
    let target = store.remember(style(secret), &key())?;
    let twin = store.remember(style("indent the zebra module with TABS."), &key())?;
    let longer = store.remember(
        style("Indent the zebra module with tabs, never spaces"),
        &key(),
    )?;
    for session in [cents, tabs, notes] {
        store.record_load(session, 1, &[target])?;
    }
    // Entry and evidence from a session that also loaded the deleted entry.
    let price = proof(cents, "Prices must stay in integer cents")?;
    let kept = store.from_evidence(price, draft("money", "Prices stay in cents"), &key())?;
    store.confirm_memory(kept)?;
    // This evidence repeats the text and is also the source of another entry.
    let quote = proof(other, &format!("Remember to {secret}! And sort imports."))?;
    let sorted = store.from_evidence(quote, draft("imports", "Sort imports"), &key())?;
    let guess = store.note(draft("guess", "Tabs seem to matter here"), notes, &key())?;

    let plan = store.deletion(target)?;
    assert_eq!(plan.entries, [target, twin]);
    assert_eq!(plan.evidence, [quote]);
    assert_eq!(plan.unlinked, [sorted]);
    assert_eq!(plan.notes, [guess]);
    assert_eq!(
        reasons(&plan, &[cents, tabs, notes, other]),
        [
            "It loaded the entry",
            "It loaded the entry",
            "It loaded the entry",
            "It contains evidence that is deleted"
        ]
    );
    assert_eq!(store.forget(&plan, false)?, plan);
    let left = |store: &Store| -> Result<Vec<_>> {
        Ok(store
            .entries()?
            .into_iter()
            .map(|e| (e.id, e.evidence))
            .collect())
    };
    let expected = [
        (kept, vec![price]),
        (sorted, vec![]),
        (guess, vec![]),
        (longer, vec![]),
    ];
    assert_eq!(left(&store)?, expected);
    drop(store);

    // The conversations are gone, also after a restart. Their evidence is not.
    let store = Store::open_in(dir.path(), &vault)?;
    assert_eq!(left(&store)?, expected);
    assert_eq!(store.evidence(None)?.len(), 1);
    assert!(store.catalog().session_ids()?.is_empty());
    assert_eq!(
        fs::read_dir(dir.path().join("sessions"))?
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|name| !name.ends_with(".lock"))
            .count(),
        0
    );
    let plan = store.deletion(guess)?;
    assert!(plan.sessions.is_empty() && plan.notes.is_empty());
    assert!(matches!(store.control(cents), Err(StoreError::Missing)));

    // Only the entry that the user kept on purpose still has these words.
    let store = Store::open_in(dir.path(), &vault)?;
    store.forget(&store.deletion(longer)?, false)?;
    drop(store);
    assert!(!on_disk(dir.path(), "zebra")?);
    Ok(())
}

#[test]
fn the_user_can_delete_notes_from_the_same_conversation() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let session = store.create_session()?;
    let target = store.remember(draft("old", "Read the old format"), &key())?;
    store.record_load(&session, 1, &[target])?;
    let guess = store.note(draft("a", "The old format matters"), &session, &key())?;
    let confirmed = store.note(draft("b", "Totals are cents"), &session, &key())?;
    store.confirm_memory(confirmed)?;
    let plan = store.deletion(target)?;
    assert_eq!(plan.notes, [guess]);
    let done = store.forget(&plan, true)?;
    assert_eq!(done.entries, [target, guess]);
    assert_eq!(
        store.entries()?.iter().map(|e| e.id).collect::<Vec<_>>(),
        [confirmed]
    );
    // The remaining note needs its session record, so only the text is gone.
    assert!(store.catalog().session_ids()?.is_empty());
    store.forget(&store.deletion(confirmed)?, false)?;
    assert!(store.entries()?.is_empty());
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

#[test]
fn recall_only_ranks_eligible_entries_and_records_only_selected_topics() -> Test {
    let root = tempdir()?;
    let store = Store::open_in(root.path(), &Vault::default())?;
    store.allow_new_memory(true)?;
    let session = store.create_session()?;
    let ordinary = store.remember(
        draft("invoice", "What is the cost of the invoice files?"),
        &key(),
    )?;
    let global = store.remember(sentence("All estimates use hours"), &key())?;
    let pinned = store.remember(draft("format", "Retain the prefix"), &key())?;
    store.pin_memory(pinned, true)?;
    for run in 0..4 {
        store.record_citation(&session, run, &[ordinary])?;
    }
    let initial = store.initial_memory("What is in the menu files?", Audience::Cloud, &[])?;
    assert_eq!(
        initial.entries.iter().map(|e| e.id).collect::<Vec<_>>(),
        [pinned, global]
    );
    assert_eq!(
        initial.topics.iter().map(|p| p.0).collect::<Vec<_>>(),
        [pinned, global]
    );
    assert_eq!(
        store.recall("invoice", Audience::Cloud, Recall::Start, &[pinned, global])?[0].id,
        ordinary
    );
    assert!(
        store
            .recall("", Audience::Local, Recall::Start, &[pinned, global])?
            .is_empty()
    );
    assert_eq!(
        store.recall("invoice", Audience::Cloud, Recall::Search, &[])?[0].id,
        ordinary
    );
    let second = store.create_session()?;
    store.record_directory(&second, Audience::Cloud, &initial.topics[..1])?;
    store.memory_local(global)?;
    assert!(store.history_allowed(&second, Audience::Cloud)?);
    assert!(
        store
            .record_directory(&second, Audience::Cloud, &initial.topics)
            .is_err()
    );
    store.memory_local(pinned)?;
    assert!(!store.history_allowed(&second, Audience::Cloud)?);
    Ok(())
}

#[test]
fn memory_trace_separates_selection_from_prepared_and_historical_rows() -> Test {
    let dir = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let session = store.create_session()?;
    let other = store.create_session()?;
    let id = store.remember(sentence("Keep the test clock frozen"), &key())?;
    let source = entry(&store.db, id)?;
    let local = Audience::Local;
    store.record_load(&session, 1, &[id])?;
    store.select_memory(&session, 2, local, &[(&source, SelectionReason::Task)])?;
    store.select_memory(&session, 2, local, &[(&source, SelectionReason::Search)])?;
    store.record_citation(&session, 2, &[id])?;
    assert!(store.dispatch_memory(&other, 2, local, &[id])?.is_empty());
    let before = store.memory_trace(&session)?;
    assert_eq!(before.rows.len(), 2);
    assert_eq!(before.rows[0].reason.as_deref(), Some("task"));
    assert!(!before.rows[0].delivered && !before.rows[0].cited);
    assert!(before.rows[1].reason.is_none() && !before.rows[1].delivered);
    assert_eq!(store.loaded_memory(&session)?, [(1, id, false)]);
    assert_eq!(store.dispatch_memory(&session, 2, local, &[id, id])?, [id]);
    store.record_citation(&session, 2, &[id])?;
    assert_eq!(store.dispatch_memory(&session, 3, local, &[id])?, [id]);
    drop(store);
    let store = Store::open_in(dir.path(), &vault)?;
    let after = store.memory_trace(&session)?;
    assert_eq!(after.rows.len(), 3);
    assert_eq!(after.rows[0].reason.as_deref(), Some("history"));
    assert!(after.rows[0].delivered && !after.rows[0].cited);
    assert!(after.rows[1].delivered && after.rows[1].cited);
    assert_eq!(
        store.loaded_memory(&session)?,
        [(1, id, false), (2, id, true)]
    );
    assert!(store.memory_trace(&other)?.rows.is_empty());
    store.forget(&store.deletion(id)?, false)?;
    assert!(store.memory_trace(&session)?.rows.is_empty());
    assert!(
        !store
            .db
            .prepare("SELECT 1 FROM memory_selection")?
            .exists([])?
    );
    Ok(())
}

#[test]
fn memory_trace_limits_work_to_the_latest_sources() -> Test {
    let dir = tempdir()?;
    let store = Store::open_in(dir.path(), &Vault::default())?;
    let session = store.create_session()?;
    let id = store.remember(sentence("Use a civil date"), &key())?;
    store.db.execute(
        "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<1025)
         INSERT INTO memory_use(session,run,entry) SELECT ?1,n,?2 FROM seq",
        rusqlite::params![session, id],
    )?;
    let result = store.memory_trace(&session)?;
    assert_eq!(result.rows.len(), 1024);
    assert!(result.truncated);
    assert_eq!(result.rows[0].run, 1025);
    assert_eq!(result.rows[1023].run, 2);
    Ok(())
}
