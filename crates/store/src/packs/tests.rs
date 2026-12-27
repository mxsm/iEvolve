use super::*;
use crate::tests::Vault;

type Test = Result<(), Box<dyn std::error::Error>>;

fn example() -> Draft<'static> {
    Draft {
        id: "cart",
        title: "Cart compatibility",
        version: 1,
        bytes: b"sample bundle with private instructions",
        offer_id: None,
    }
}

#[test]
fn a_version_is_immutable_encrypted_and_local_to_one_project() -> Test {
    let dir = tempfile::tempdir()?;
    let other = tempfile::tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let first = example();
    let saved = store.save_pack(first)?;
    assert_eq!(saved, store.save_pack(first)?);
    assert_eq!(saved.source, "user");
    assert_eq!(saved.effect_claim, "unproven");
    assert_eq!(saved.state, "draft");
    assert_eq!(saved.parent_version, None);
    assert_eq!(saved.content_sha, crate::blob::digest(first.bytes));
    let path = dir.path().join("blobs").join(&saved.content_sha);
    let encrypted = std::fs::read(&path)?;
    assert!(
        !encrypted
            .windows(first.bytes.len())
            .any(|v| v == first.bytes)
    );
    let conflicting = Draft {
        bytes: b"changed",
        ..first
    };
    assert!(store.save_pack(conflicting).is_err());
    let second = store.save_pack(Draft {
        version: 5,
        ..conflicting
    })?;
    assert_eq!(second.parent_version, Some(1));
    assert!(
        store
            .save_pack(Draft {
                version: 3,
                ..first
            })
            .is_err()
    );
    drop(store);
    let store = Store::open_in(dir.path(), &vault)?;
    assert_eq!(store.pack_versions()?, [second.clone(), saved]);
    assert_eq!(store.pack_content("cart", 1)?, first.bytes);
    assert_eq!(store.pack_content("cart", 5)?, conflicting.bytes);
    let foreign = Store::open_in(other.path(), &vault)?;
    assert!(foreign.pack_versions()?.is_empty());
    assert!(foreign.pack_content("cart", 1).is_err());
    std::fs::copy(dir.path().join("blobs").join(second.content_sha), &path)?;
    assert!(store.pack_content("cart", 1).is_err());
    assert!(store.save_pack(first).is_err());
    Ok(())
}

#[test]
fn failed_catalog_write_leaves_no_registered_bundle_or_partial_version() -> Test {
    let dir = tempfile::tempdir()?;
    let vault = Vault::default();
    let store = Store::open_in(dir.path(), &vault)?;
    let draft = example();
    assert!(
        store
            .save_pack(Draft {
                offer_id: Some(99),
                ..draft
            })
            .is_err()
    );
    store.db.execute_batch(
        "CREATE TEMP TRIGGER abort_save AFTER INSERT ON pack_version
        BEGIN SELECT RAISE(ABORT,'interrupted'); END;",
    )?;
    assert!(store.save_pack(draft).is_err());
    assert!(store.pack_versions()?.is_empty());
    assert!(!store.db.prepare("SELECT 1 FROM pack")?.exists([])?);
    let sha = crate::blob::digest(draft.bytes);
    assert!(store.read_blob(&sha).is_err());
    drop(store);
    let reopened = Store::open_in(dir.path(), &vault)?;
    assert!(!dir.path().join("blobs").join(sha).exists());
    assert_eq!(reopened.save_pack(draft)?.version, 1);
    Ok(())
}
