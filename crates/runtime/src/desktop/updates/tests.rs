use super::*;
use crate::desktop::{Action, test_client};
type Test = std::result::Result<(), Box<dyn std::error::Error>>;

#[test]
fn a_disabled_or_local_project_cannot_dispatch_updates_or_change_the_owner_in_preferences() -> Test
{
    let root = tempfile::tempdir()?;
    let path = root.path().join("sample");
    std::fs::create_dir(&path)?;
    let access = test_client(root.path());
    let id = access.remember_project(&path)?;
    let client = Desktop::new(access.clone());
    assert!(!client.updates(&id)?.data.enabled);
    assert!(!client.updates(&id)?.data.authorized);
    assert!(client.authorize_update(&id, "github.com", true).is_err());
    assert!(client.authorize_update(&id, "github.com", false).is_err());
    assert!(
        client
            .authorize_update(&id, "other.example", false)
            .is_err()
    );
    let mut prefs = client.preferences()?.data;
    prefs.values.update_project = Some(id.clone());
    assert!(matches!(
        client.act(Action::Configure {
            revision: prefs.revision,
            values: prefs.values
        }),
        ActionResult::Refused { .. }
    ));
    assert!(client.preferences()?.data.values.update_project.is_none());
    assert!(
        access
            .connections(&path)?
            .iter()
            .all(|c| c.outcome == "blocked")
    );
    Ok(())
}

#[test]
fn never_install_unsigned_oversized_or_substituted_packages() {
    assert!(
        VerifiedInstaller::verify("bogus", br#"{"payload":"bad","signature":"bad"}"#, b"MZ")
            .is_err()
    );
    assert!(VerifiedInstaller::verify("", &vec![0; MAX_METADATA + 1], b"MZ").is_err());
    for url in [
        "http://github.com/x",
        "https://github.com.me/x",
        "https://user@github.com/x",
        "https://github.com:8123/x",
        "https://127.0.0.1/x",
    ] {
        assert!(destination(url).is_err());
    }
}

#[test]
fn the_log_precedes_transport_and_disabling_prevents_the_next_redirect() -> Test {
    let root = tempfile::tempdir()?;
    let path = root.path().join("demo");
    std::fs::create_dir(&path)?;
    let access = test_client(root.path());
    let project = access.remember_project(&path)?;
    let other = root.path().join("other");
    std::fs::create_dir(&other)?;
    let id = access.remember_project(&other)?;
    let client = Desktop::new(access.clone());
    access.consent.configure(
        &path,
        &crate::Settings {
            level: crate::Level::Selected,
            domains: HOSTS.map(str::to_owned).into_iter().collect(),
            fetch: true,
            ..Default::default()
        },
    )?;
    assert!(client.updates(&project)?.data.authorized);
    let mut prefs = client.preferences()?.data;
    prefs.values.update_project = Some(project.clone());
    client.save_preferences(&prefs.revision, prefs.values)?;
    let fresh = Desktop::new(access.clone());
    assert!(fresh.updates(&project)?.data.enabled);
    assert!(!fresh.updates(&id)?.data.enabled);
    fresh.authorize_update(&project, HOSTS[0], true)?;
    let log = fresh.project_access(&project)?.data.connections;
    assert_eq!(log.len(), 1);
    assert_eq!(
        (&*log[0].kind, &*log[0].domain, &*log[0].outcome),
        ("desktop_update", HOSTS[0], "attempt")
    );
    assert!(access.connections(&other)?.is_empty());
    fresh.update_action(&project, UpdateStep::Disable, |_| {
        panic!("installation attempted")
    })?;
    assert!(client.authorize_update(&project, HOSTS[1], true).is_err());
    access.consent.configure(&path, &Default::default())?;
    assert!(client.authorize_update(&project, HOSTS[1], false).is_err());
    assert_eq!(
        access
            .connections(&path)?
            .last()
            .ok_or("missing log")?
            .outcome,
        "blocked"
    );
    Ok(())
}
