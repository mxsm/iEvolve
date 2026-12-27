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
