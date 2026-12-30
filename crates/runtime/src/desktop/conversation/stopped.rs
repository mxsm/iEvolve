use super::*;
use crate::desktop::test_client;

#[test]
fn a_briefly_busy_journal_does_not_lose_or_duplicate_a_stopped_turn()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("shop");
    std::fs::create_dir(&path)?;
    let access = test_client(temp.path());
    let project = access.remember_project(&path)?;
    let root = access.consent.state_root(&path, true)?;
    let id = Session::open(&root, &*access.credentials, None)?
        .id()
        .to_owned();
    let (client, _) = access.claim(&path, Some(&id))?;
    let task = Conversation {
        client,
        path,
        id,
        route: format!("{project}-"),
        scope: Arc::default(),
    };
    let mut writer = task.journal()?;
    let model = crate::select(crate::LOCAL_MODEL, None)?;
    writer.select_model(&model.model, &model.effort)?;
    writer.desktop_scope(Context::default())?;
    writer.display_input("Review the cart".into())?;
    assert!(matches!(task.journal(),Err(e) if e.code=="session_busy"));
    // Simulate the last reference to a timed-out turn still being released.
    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(40));
            drop(writer);
        });
        task.failure(refused("time_limit"));
    });
    let route = task.key();
    drop(task);
    let session = Desktop::new(access).session(&route)?.data.data;
    assert_eq!(session.problem.ok_or("lost failure")?.code, "time_limit");
    let notices = session.items.iter().filter(|item| {
        matches!(item, crate::desktop::SessionItem::Earlier { text } if text.contains("time_limit"))
    });
    assert_eq!(notices.count(), 1);
    assert_eq!(session.checks.passed, 0);
    Ok(())
}
