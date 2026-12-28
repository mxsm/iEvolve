use super::*;
use crate::desktop::{Action, ActionResult, Desktop, test_client};
use std::fs;
type Test = Result<(), Box<dyn std::error::Error>>;

#[test]
fn desktop_edits_and_direct_edits_use_one_profile_and_cannot_override_grants() -> Test {
    let temp = tempfile::tempdir()?;
    let a = test_client(temp.path());
    let desktop = Desktop::new(a.clone());
    let first = desktop.preferences()?.data;
    let mut values = first.values;
    values.model = "gpt-6-luna".into();
    values.effort = "none".into();
    values.max_micros = Some(120000);
    let save = Action::Configure {
        revision: first.revision,
        values,
    };
    assert!(matches!(desktop.act(save), ActionResult::Done { .. }));
    let reloaded = test_client(temp.path());
    let saved = reloaded.preferences()?;
    assert_eq!(
        saved.selection()?,
        crate::select("gpt-6-luna", Some("none"))?
    );
    assert_eq!(saved.cap(1000), 1000);
    assert_eq!(saved.cap(5000000), 120000);
    let before = desktop.preferences()?.data;
    let path = temp.path().join("state/preferences.json");
    fs::write(
        &path,
        r#"{"model":"gpt-6.3-astra","effort":"max","maxMicros":0}"#,
    )?;
    assert!(matches!(
        desktop.act(Action::Configure {
            revision: before.revision,
            values: before.values
        }),
        ActionResult::Stale
    ));
    let changed = Desktop::new(a.clone()).configured()?;
    assert_eq!(
        changed.access.selection,
        Some(crate::select("gpt-6.3-astra", Some("max"))?)
    );
    assert_eq!(a.preferences()?.cap(800), 0);
    for invalid in [
        r#"{"mode":"auto"}"#,
        r#"{"openai":true}"#,
        r#"{"model":"untrusted"}"#,
        r#"{"maxMicros":-1}"#,
        r#"{"theme":"unsafe"}"#,
        r#"{"executor":"all"}"#,
        r#"{"executor":"pi","mode":"read"}"#,
    ] {
        fs::write(&path, invalid)?;
        assert!(a.preferences().is_err(), "{invalid}");
    }
    Ok(())
}

#[test]
fn project_options_are_isolated_and_local_only_rejects_import_before_the_picker() -> Test {
    let temp = tempfile::tempdir()?;
    let a = test_client(temp.path());
    let (first, second) = (temp.path().join("first"), temp.path().join("second"));
    fs::create_dir(&first)?;
    fs::create_dir(&second)?;
    let (p, q) = (a.remember_project(&first)?, a.remember_project(&second)?);
    let d = Desktop::new(a.clone());
    let initial = d.project_settings(&p)?.data;
    assert!(!initial.learning.unwrap_or(false));
    assert!(!initial.allow_import);
    assert!(
        d.change_setting(
            &p,
            &initial.revision,
            ProjectSetting::ImportKey {},
            || panic!("credential picker opened")
        )
        .is_err()
    );
    let other = d.project_settings(&q)?.data;
    assert!(a.consent.existing_state_root(&first)?.is_none());
    assert!(a.consent.existing_state_root(&second)?.is_none());
    assert!(matches!(
        d.act(Action::ProjectSetting {
            project: q.clone(),
            revision: initial.revision.clone(),
            change: ProjectSetting::Recall { enabled: false }
        }),
        ActionResult::Stale
    ));
    assert!(matches!(
        d.act(Action::ProjectSetting {
            project: p.clone(),
            revision: initial.revision,
            change: ProjectSetting::Recall {
                enabled: !initial.recall
            }
        }),
        ActionResult::Done { .. }
    ));
    let mut reopened = test_client(temp.path());
    reopened.credentials = a.credentials.clone();
    let again = Desktop::new(reopened);
    assert_ne!(again.project_settings(&p)?.data.recall, initial.recall);
    assert_eq!(again.project_settings(&q)?.data.recall, other.recall);
    assert_eq!(again.project_settings(&p)?.data.learning, initial.learning);
    assert!(
        serde_json::from_str::<ProjectSetting>(r#"{"op":"importKey","path":"not-accepted"}"#)
            .is_err()
    );
    Ok(())
}
