use super::*;
use crate::tests::Vault;
type Test = Result<(), Box<dyn std::error::Error>>;
use std::fs;
use tempfile::tempdir;

#[test]
fn prompt_once_opt_in_and_revoke_across_restarts() -> Test {
    let root = tempdir()?;
    let other = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(root.path(), &vault)?;
    let session = store.create_session()?;
    let key = SecretString::from("");
    assert_eq!(
        store.collect(&session, 1, Kind::Goal, "before", &key)?,
        None
    );
    assert!(store.claim_evidence_prompt()?);
    drop(store);
    let store = Store::open_in(root.path(), &vault)?;
    assert!(!store.claim_evidence_prompt()?);
    assert!(!store.collecting()?);
    store.set_collection(true)?;
    assert!(store.collecting()?);
    store.collect(&session, 2, Kind::Correction, "  exactly\nas typed.", &key)?;
    store.set_collection(false)?;
    assert_eq!(store.collect(&session, 3, Kind::Goal, "after", &key)?, None);
    drop(store);
    let store = Store::open_in(root.path(), &vault)?;
    let all = store.evidence(None)?;
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].text, "  exactly\nas typed.");
    assert_eq!((all[0].source.as_str(), all[0].important), ("user", true));
    let b = Store::open_in(other.path(), &vault)?;
    assert!(b.evidence(None)?.is_empty());
    assert!(b.claim_evidence_prompt()?);
    Ok(())
}

#[test]
fn database_rejects_rewrites_and_false_attribution() -> Test {
    let root = tempdir()?;
    let store = Store::open_in(root.path(), &Vault::default())?;
    let session = store.create_session()?;
    let key = SecretString::from("");
    store.set_collection(true)?;
    let id = store
        .collect(&session, 1, Kind::Paste, "pasted", &key)?
        .ok_or("missing paste")?;
    assert_eq!(store.evidence(None)?[0].source, "outside");
    let db = &store.db;
    assert!(
        db.execute("UPDATE evidence SET body='changed'", [])
            .is_err()
    );
    assert!(db.execute("INSERT OR REPLACE INTO evidence(id,session,sequence,kind,source,body) VALUES(?1,?2,1,'goal','user','replacement')",rusqlite::params![id,session]).is_err());
    let insert = "INSERT INTO evidence(session,sequence,kind,source,body) VALUES(?1,2,?2,?3,'x')";
    for kind in ["paste", "check", "repair", "model", "refusal"] {
        assert!(db.execute(insert, [&session, kind, "user"]).is_err());
    }
    assert!(db.execute(insert, [&session, "goal", "outside"]).is_err());
    assert!(
        db.execute(
            "INSERT INTO evidence(session,sequence,kind,source,body) VALUES(?1,2,'goal','user',?2)",
            [&session, &"文".repeat(4001)]
        )
        .is_err()
    );
    db.execute(insert, [&session, "goal", "user"])?;
    store.set_collection(false)?;
    assert!(db.execute(insert, [&session, "goal", "user"]).is_err());
    assert_eq!(store.evidence(None)?[0].text, "pasted");
    Ok(())
}

#[test]
fn redacts_before_files_fts_and_export_and_searches_both_languages() -> Test {
    let root = tempdir()?;
    let store = Store::open_in(root.path(), &Vault::default())?;
    let session = store.create_session()?;
    store.set_collection(true)?;
    let key = SecretString::from("fixture-secret-value");
    let tail = format!(
        "修复消息格式 parseHTTPReply message_id fixture-secret-value sk-{}",
        "0123456789abcdefABCDEF"
    );
    let short = "字".repeat(4000);
    store.collect(&session, 1, Kind::Requirement, &short, &key)?;
    store.collect(&session, 2, Kind::Repair, &format!("{short} {tail}"), &key)?;
    store.collect(&session, 3, Kind::Refusal, "no fixture-secret-value", &key)?;
    let all = store.evidence(None)?;
    assert_eq!(all[0].text, short);
    assert_eq!(
        all[1].text,
        format!("{short} 修复消息格式 parseHTTPReply message_id [REDACTED] [REDACTED]")
    );
    assert!(all[1].important);
    assert_eq!(all[2].text, "no [REDACTED]");
    let shape: (i64, i64) = store.db.query_row(
        "SELECT length(body),file IS NULL FROM evidence WHERE sequence=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert_eq!(shape, (4000, 1));
    let file: String =
        store
            .db
            .query_row("SELECT file FROM evidence WHERE body IS NULL", [], |r| {
                r.get(0)
            })?;
    assert!(root.path().join("evidence").join(file).is_file());
    for query in [
        "消息",
        "消息格式",
        "parseHTTPReply",
        "http",
        "reply",
        "message_id",
        "id",
        "格式 parse",
    ] {
        assert_eq!(store.evidence(Some(query))?, [all[1].clone()], "{query}");
    }
    for query in ["\"*", "fixture", "0123456789abcdefABCDEF"] {
        assert!(store.evidence(Some(query))?.is_empty());
    }
    let mut bytes = serde_json::to_vec(&all)?;
    // Windows locks the shared-memory file while the catalog is open.
    bytes.extend(fs::read(root.path().join("state.db-wal"))?);
    drop(store);
    for dir in [root.path().to_owned(), root.path().join("evidence")] {
        for e in fs::read_dir(dir)? {
            let path = e?.path();
            if path.is_file() {
                bytes.extend(fs::read(path)?);
            }
        }
    }
    for secret in ["fixture-secret-value", "0123456789abcdefABCDEF"] {
        assert!(!bytes.windows(secret.len()).any(|w| w == secret.as_bytes()));
    }
    Ok(())
}

#[test]
fn expiry_removes_search_text_and_files_only_after_last_dependency() -> Test {
    let root = tempdir()?;
    let store = Store::open_in(root.path(), &Vault::default())?;
    let session = store.create_session()?;
    store.set_collection(true)?;
    let key = SecretString::from("");
    let body = "uniqueEvidenceMarker ".repeat(240);
    let a = store
        .collect(&session, 1, Kind::Check, &body, &key)?
        .ok_or("missing check")?;
    store.collect(&session, 2, Kind::Check, &body, &key)?;
    let when = store.evidence(None)?[0].collected_at;
    store.db.execute(
        "INSERT INTO evidence_link(memory_id,evidence_id) VALUES(7,?1)",
        [a],
    )?;
    assert_eq!(store.expire_before(when - 1)?, 0);
    assert_eq!(store.expire_before(when + 60)?, 1);
    assert_eq!(store.evidence(Some("marker"))?[0].id, a);
    store.db.execute("DELETE FROM evidence_link", [])?;
    assert_eq!(store.expire_before(when + 60)?, 1);
    assert!(store.evidence(Some("marker"))?.is_empty());
    assert!(store.evidence(None)?.is_empty());
    assert_eq!(fs::read_dir(root.path().join("evidence"))?.count(), 0);
    Ok(())
}

#[test]
fn a_saved_pack_blocks_expiry_but_allows_explicit_evidence_deletion() -> Test {
    let root = tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(root.path(), &vault)?;
    let session = store.create_session()?;
    store.set_collection(true)?;
    let key = SecretString::from("");
    let body = "Keep old readers working. ".repeat(180);
    let id = store
        .collect(&session, 1, Kind::Correction, &body, &key)?
        .ok_or("missing correction")?;
    store.collect(&session, 2, Kind::Goal, "unrelated", &key)?;
    // A build without learning must still honor an earlier build's links.
    let hash = store.put_blob(b"pack")?;
    store
        .db
        .execute("INSERT INTO pack(id,title) VALUES('test','Test')", [])?;
    store.db.execute(
        "INSERT INTO pack_version(pack_id,version,title,content_sha,source,offer_id,review_id)
         VALUES('test',1,'Test',?1,'review',3,4)",
        [&hash],
    )?;
    store
        .db
        .execute("INSERT INTO pack_evidence VALUES('test',1,?1)", [id])?;
    store.db.execute_batch(
        "UPDATE pack_version SET state='canary';
         UPDATE pack SET active_version=1;
         INSERT INTO approval(id,pack_id,version,content_sha,scope,decision,decided_by)
         SELECT 'legacy',pack_id,version,content_sha,'project','approve','user' FROM pack_version;
         INSERT INTO evaluation_run(pack_id,version,content_sha)
         SELECT pack_id,version,content_sha FROM pack_version;
         INSERT INTO approval_report(approval,run,revision,report_sha,proven)
         VALUES('legacy',1,1,printf('%064d',0),0);
         INSERT INTO pack_decision_import VALUES('legacy');",
    )?;
    drop(store);

    let store = Store::open_in(root.path(), &vault)?;
    assert_eq!(store.expire_before(i64::MAX)?, 1);
    assert_eq!(store.evidence(Some("readers"))?[0].text, body);
    let draft = crate::memory::Draft {
        topic: "Protocol".into(),
        scope: "project".into(),
        text: "Keep old readers working.".into(),
        cues: vec![],
    };
    let memory = store.from_evidence(id, draft, &key)?;
    let plan = store.deletion(memory)?;
    assert_eq!(plan.evidence, [id]);
    store.forget(&plan, false)?;
    assert!(store.evidence(None)?.is_empty());
    assert_eq!(fs::read_dir(root.path().join("evidence"))?.count(), 0);
    assert!(
        !store
            .db
            .prepare("SELECT 1 FROM pack_evidence")?
            .exists([])?
    );
    assert!(store.db.prepare("SELECT 1 FROM pack_version")?.exists([])?);
    let history = store.read_decisions("test")?;
    assert_eq!(history.len(), 2);
    assert_eq!(history[1].evidence, [id]);
    assert_eq!(history[1].reason.as_deref(), Some("evidence_removed"));
    assert_eq!(history[1].report, Some(1));
    drop(store);
    let store = Store::open_in(root.path(), &vault)?;
    assert_eq!(store.read_decisions("test")?, history);
    assert!(
        store
            .db
            .prepare(
                "SELECT 1 FROM pack p JOIN pack_version v ON v.pack_id=p.id
         JOIN approval a ON a.pack_id=v.pack_id AND a.version=v.version
         WHERE p.active_version IS NULL AND v.state='suspended'
         AND a.decision='suspend' AND a.decided_by='rule'",
            )?
            .exists([])?
    );
    Ok(())
}
