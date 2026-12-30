use super::*;
use crate::tests::Vault;

#[test]
fn saved_edits_are_encrypted_bound_to_run_and_project_and_erasable()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let a = root.path().join("a");
    let b = root.path().join("b");
    let vault = Vault::default();
    let id = "a".repeat(32);
    let other = "b".repeat(32);
    let content = b"synthetic draft change";
    let store = Store::open_in(&a, &vault)?;
    assert!(store.write_handoff("../invalid", content).is_err());
    store.write_handoff(&id, content)?;
    let sealed = fs::read(store.handoff_path(&id)?)?;
    assert!(!sealed.windows(content.len()).any(|part| part == content));
    drop(store);

    let store = Store::open_in(&a, &vault)?;
    assert_eq!(store.read_handoff(&id)?, content);
    let second = Store::open_in(&b, &vault)?;
    fs::write(second.handoff_path(&id)?, &sealed)?;
    assert!(second.read_handoff(&id).is_err());
    fs::write(store.handoff_path(&other)?, &sealed)?;
    assert!(store.read_handoff(&other).is_err());
    store.write_handoff(&id, b"updated")?;
    assert_eq!(store.read_handoff(&id)?, b"updated");
    store.remove_handoff(&id)?;
    assert!(store.read_handoff(&id).is_err());
    Ok(())
}

#[test]
fn publication_progress_has_its_own_project_and_run_identity()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let vault = Vault::default();
    let id = "a".repeat(32);
    let one = Store::open_in(&root.path().join("one"), &vault)?;
    let two = Store::open_in(&root.path().join("two"), &vault)?;
    one.write_handoff(&id, b"handoff")?;
    assert!(one.write_publication("..", b"invalid").is_err());
    one.write_publication(&id, b"secret path")?;
    let sealed = fs::read(publication_path(&one.root, &id)?)?;
    assert!(!sealed.windows(11).any(|w| w == b"secret path"));
    fs::write(publication_path(&two.root, &id)?, &sealed)?;
    assert!(two.read_publication(&id).is_err());
    let different = "b".repeat(32);
    fs::write(publication_path(&one.root, &different)?, &sealed)?;
    assert!(one.read_publication(&different).is_err());
    one.write_publication(&id, b"completed")?;
    assert_eq!(
        one.read_publication(&id)?.as_deref(),
        Some(&b"completed"[..])
    );
    one.remove_publication(&id)?;
    assert!(one.read_publication(&id)?.is_none());
    assert_eq!(one.read_handoff(&id)?, b"handoff");
    Ok(())
}
