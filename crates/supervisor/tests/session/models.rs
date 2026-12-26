use super::{A, B, BODY, Session, Store, Test, Vault, command, request};

const LOCAL: &str = "qwen3:1.7b";

fn local() -> Option<(String, String)> {
    Some((LOCAL.into(), "none".into()))
}

#[test]
fn empty_sessions_remember_the_explicit_choice_without_a_transport_request() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    assert_eq!(Session::selected(root, &vault, &id)?, None);
    session.select_model(LOCAL, "none")?;
    assert_eq!(Session::selected(root, &vault, &id)?, local());
    drop(session);

    let mut restored = Session::open(root, &vault, Some(&id))?;
    restored.select_model(LOCAL, "none")?;
    assert!(restored.select_model(" ", "none").is_err());
    assert!(restored.select_model(LOCAL, "").is_err());
    assert_eq!(Store::observe(root, &vault, &id)?.len(), 1);
    assert!(Session::observe(root, &vault, &id)?.is_empty());
    assert!(restored.history()?.is_none());
    restored.select_model("test", "low")?;
    restored.select_model("test", "high")?;
    assert_eq!(Store::observe(root, &vault, &id)?.len(), 3);
    assert_eq!(
        Session::selected(root, &vault, &id)?,
        Some(("test".into(), "high".into()))
    );
    Ok(())
}

#[test]
fn an_effort_only_switch_is_also_a_durable_choice() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    let mut session = Session::open(root, &vault, None)?;
    let id = session.id().to_owned();
    let mut next = request()?;
    session.select_model(&next.model, &next.effort)?;
    session.sent(&next, BODY)?;
    session.completed(&[])?;
    session.checkpoint(A)?;
    next.effort = "high".into();
    session.start_segment(&next, "Changed effort")?;
    session.rewind(1)?;
    drop(session);
    assert_eq!(
        Session::selected(root, &vault, &id)?,
        Some((next.model, next.effort))
    );
    Ok(())
}

#[test]
fn switches_are_atomic_and_rewinds_compaction_and_forks_cannot_change_the_destination() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("parent");
    let vault = Vault::default();
    let mut session = Session::open(&root, &vault, None)?;
    let id = session.id().to_owned();
    let first = request()?;
    session.checkpoint(A)?;
    session.sent(&first, BODY)?;
    session.completed(&[])?;
    // Older journals have a request, but no explicit choice.
    let prior = Some((first.model.clone(), first.effort.clone()));
    assert_eq!(Session::selected(&root, &vault, &id)?, prior);
    session.select_model(&first.model, &first.effort)?;
    session.snapshot_taken(B)?;
    session.checkpoint(B)?;
    let mut next = first.clone();
    next.model = LOCAL.into();
    next.effort = "none".into();
    let before = Store::observe(&root, &vault, &id)?.len();
    assert!(session.start_segment(&next, "").is_err());
    assert_eq!(Session::selected(&root, &vault, &id)?, prior);
    session.start_segment(&next, "changed destination")?;
    session.select_model(LOCAL, "none")?;
    assert_eq!(Store::observe(&root, &vault, &id)?.len(), before + 1);
    drop(session);

    let mut session = Session::open(&root, &vault, Some(&id))?;
    assert_eq!(Session::selected(&root, &vault, &id)?, local());
    for message in [2, 1] {
        let fork = dir.path().join(format!("fork-{message}"));
        let child = session.fork_to(message, &fork, &vault)?;
        assert_eq!(Session::selected(&fork, &vault, child.id())?, local());
        session.rewind(message)?;
        assert_eq!(Session::selected(&root, &vault, &id)?, local());
        assert_eq!(
            serde_json::to_vec(&session.history()?)?,
            serde_json::to_vec(&child.history()?)?
        );
        if message == 2 {
            assert_eq!(
                serde_json::to_vec(&session.history()?)?,
                serde_json::to_vec(&first)?
            );
            session.start_segment(&first, "compact the old conversation")?;
            assert_eq!(Session::selected(&root, &vault, &id)?, local());
        } else {
            assert!(session.history()?.is_none());
        }
    }
    Ok(())
}

#[test]
fn changing_a_preference_cannot_settle_or_hide_an_interrupted_action() -> Test {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let vault = Vault::default();
    for task in ["read", "shell"] {
        let mut session = Session::open(root, &vault, None)?;
        let id = session.id().to_owned();
        let pending = command("pending", task)?;
        if task == "read" {
            session.read_started(&pending)?;
        } else {
            session.command_started(&pending)?;
        }
        drop(session);
        let mut session = Session::open(root, &vault, Some(&id))?;
        session.select_model(LOCAL, "none")?;
        drop(session);
        assert_eq!(Session::selected(root, &vault, &id)?, local());
        let mut session = Session::open(root, &vault, Some(&id))?;
        assert!(
            session
                .history()
                .is_err_and(|e| e.code == "command_check_required")
        );
        assert!(session.sent(&request()?, BODY).is_err());
        assert!(session.start_segment(&request()?, "switch").is_err());
        if task == "read" {
            assert_eq!(
                serde_json::to_vec(&session.pending_reads())?,
                serde_json::to_vec(&[pending])?
            );
        } else {
            assert_eq!(
                serde_json::to_vec(&session.pending_command())?,
                serde_json::to_vec(&pending)?
            );
        }
    }
    Ok(())
}
