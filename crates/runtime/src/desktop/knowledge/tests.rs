use super::*;
use crate::desktop::{Action, Prompts, test_client};
use std::{
    fs,
    time::{Duration, Instant},
};
type Test = std::result::Result<(), Box<dyn std::error::Error>>;

fn answer(
    desktop: &Desktop,
    project: &str,
) -> std::result::Result<ApprovalRequest, Box<dyn std::error::Error>> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(6) {
        if let Some(request) = desktop.knowledge_review(project)?.data {
            return Ok(request);
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    Err("review missing".into())
}

#[test]
fn a_rendered_memory_never_contains_the_current_credential_or_admits_an_extra_approval() -> Test {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("shop");
    fs::create_dir(&path)?;
    let access = test_client(temp.path());
    let project = access.remember_project(&path)?;
    access.memory_command(&path, "/remember Sample synthetic-test-key text")?;
    access
        .credentials
        .save(crate::access::NAME, &"synthetic-test-key".into())?;
    let desktop = Desktop::new(access);
    let view = desktop.knowledge(&project)?.data;
    assert!(!serde_json::to_string(&view)?.contains("synthetic-test-key"));
    assert!(
        serde_json::from_value::<KnowledgeChange>(serde_json::json!({
            "op":"reviewPack","id":"test","version":1,"step":"trial","approved":true
        }))
        .is_err()
    );
    assert!(matches!(
        desktop.act(Action::ManageKnowledge {
            project,
            revision: view.revision,
            change: KnowledgeChange::Confirm {
                id: "1 /memory on".into()
            }
        }),
        ActionResult::Refused { .. }
    ));
    Ok(())
}

#[test]
fn memory_sources_link_only_to_listed_sessions_in_the_current_project() -> Test {
    use ievolve_store::{evidence::Kind, memory::Draft};
    use ievolve_supervisor::Session;
    let temp = tempfile::tempdir()?;
    let access = test_client(temp.path());
    let desktop = Desktop::new(access.clone());
    let first = temp.path().join("one");
    let second = temp.path().join("two");
    fs::create_dir(&first)?;
    fs::create_dir(&second)?;
    let first_key = access.remember_project(&first)?;
    let second_key = access.remember_project(&second)?;
    let mut sessions = Vec::new();
    let secret = SecretString::from("");
    for path in [&first, &second] {
        let root = access.consent.state_root(path, true)?;
        let session = {
            let mut live = Session::open(&root, &*access.credentials, None)?;
            live.display_input("Keep the product code".into())?;
            live.id().to_string()
        };
        sessions.push(session.clone());
        let store = access.project_store(path)?;
        store.set_collection(true)?;
        let evidence = store
            .collect(
                &session,
                1,
                Kind::Requirement,
                "Keep the product code",
                &secret,
            )?
            .ok_or("evidence")?;
        store.from_evidence(
            evidence,
            Draft {
                topic: "Order".into(),
                scope: "cart".into(),
                cues: vec![],
                text: "Keep the product code".into(),
            },
            &secret,
        )?;
    }
    let one = desktop.knowledge(&first_key)?.data;
    assert_eq!(
        one.memories[0].sessions.as_deref(),
        Some([format!("{first_key}-{}", sessions[0])].as_slice())
    );
    let other = desktop.knowledge(&second_key)?.data;
    assert_eq!(other.memories[0].text, one.memories[0].text);
    assert_eq!(
        other.memories[0].sessions.as_deref(),
        Some([format!("{second_key}-{}", sessions[1])].as_slice())
    );
    assert!(!serde_json::to_string(&other)?.contains(&sessions[0]));
    assert!(!serde_json::to_string(&one)?.contains(&sessions[1]));
    Ok(())
}

#[test]
fn memory_operations_are_scoped_and_deletion_requires_the_current_review() -> Test {
    let temp = tempfile::tempdir()?;
    let access = test_client(temp.path());
    let path = temp.path().join("cart");
    let other = temp.path().join("other");
    fs::create_dir(&path)?;
    fs::create_dir(&other)?;
    let project = access.remember_project(&path)?;
    let second = access.remember_project(&other)?;
    let prompts = Prompts::default();
    let desktop = Desktop::new(access.clone()).with_prompts(prompts.clone());
    assert!(desktop.knowledge(&project)?.data.memories.is_empty());
    assert!(access.consent.existing_state_root(&path)?.is_none());
    access.memory_command(&path, "/remember Preserve IDs")?;
    access.memory_command(&other, "/remember Foreign entry")?;
    let snapshot = desktop.knowledge(&project)?.data;
    let id = snapshot.memories[0].id.clone();
    assert_eq!(snapshot.memories[0].text, "Preserve IDs");
    let pin = |key: &str| {
        desktop.act(Action::ManageKnowledge {
            project: key.into(),
            revision: snapshot.revision.clone(),
            change: KnowledgeChange::Pin {
                id: id.clone(),
                pinned: true,
            },
        })
    };
    assert!(matches!(pin(&second), ActionResult::Stale));
    assert!(matches!(pin(&project), ActionResult::Done { .. }));
    assert!(matches!(pin(&project), ActionResult::Stale));
    let current = Desktop::new(access.clone()).knowledge(&project)?.data;
    assert!(current.memories[0].pinned);
    assert!(access.project_store(&path)?.entries()?[0].pinned);
    assert!(!access.project_store(&other)?.entries()?[0].pinned);
    for allow in [false, true] {
        let action = Action::ManageKnowledge {
            project: project.clone(),
            revision: current.revision.clone(),
            change: KnowledgeChange::Delete { id: id.clone() },
        };
        let client = desktop.clone();
        let task = std::thread::spawn(move || client.act(action));
        let request = answer(&desktop, &project)?;
        assert!(desktop.knowledge_review(&second)?.data.is_none());
        assert!(
            request
                .facts
                .iter()
                .any(|f| f.value.contains("Preserve IDs"))
        );
        assert!(matches!(
            prompts.approve(&request.session, &request.id, "wrong", true),
            ActionResult::Stale
        ));
        assert!(matches!(
            prompts.approve(&request.session, &request.id, &request.digest, allow),
            ActionResult::Done { .. }
        ));
        assert_eq!(
            matches!(
                task.join().map_err(|_| "delete")?,
                ActionResult::Done { .. }
            ),
            allow
        );
        assert_eq!(access.project_store(&path)?.entries()?.is_empty(), allow);
    }
    assert_eq!(access.project_store(&other)?.entries()?.len(), 1);
    Ok(())
}

#[cfg(feature = "learning")]
#[test]
fn desktop_review_uses_the_terminal_evidence_and_each_interactive_decision() -> Test {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("orders");
    fs::create_dir(&path)?;
    let access = test_client(temp.path());
    let project = access.remember_project(&path)?;
    let version = access.add_pack(
        &path,
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/packs/external-message-compat")
            .as_path(),
    )?;
    let prompts = Prompts::default();
    let desktop = Desktop::new(access.clone()).with_prompts(prompts.clone());
    let review = |revision: String| Action::ManageKnowledge {
        project: project.clone(),
        revision,
        change: KnowledgeChange::ReviewPack {
            id: version.id.clone(),
            version: version.version,
            step: PackStep::Trial,
        },
    };
    let first = desktop.knowledge(&project)?.data;
    assert!(first.packs[0].review.is_none());
    assert!(!first.packs[0].proven);
    assert!(!matches!(
        desktop.act(review(first.revision)),
        ActionResult::Done { .. }
    ));
    assert!(!matches!(
        desktop.act(Action::Pack {
            name: version.id.clone(),
            enabled: true
        }),
        ActionResult::Done { .. }
    ));
    crate::eval::approval_fixture(&access, &path, &version, true)?;
    for case in ["deny", "replace", "allow"] {
        let view = desktop.knowledge(&project)?.data;
        assert_eq!(view.packs[0].review, Some(PackStep::Trial));
        let action = review(view.revision);
        let client = desktop.clone();
        let task = std::thread::spawn(move || client.act(action));
        for step in 0..3 {
            let request = answer(&desktop, &project)?;
            let facts = request
                .facts
                .iter()
                .map(|f| f.value.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                facts.contains(&version.content_sha)
                    && facts.contains("Benefit unproven")
                    && facts.contains("D minus B")
                    && facts.contains("python3 -m unittest tests.test_compatibility"),
                "{facts}"
            );
            assert!(request.facts[0].value.contains(
                [
                    "Run this exact command locally with your file and network access",
                    "acknowledge",
                    "Approve"
                ][step]
            ));
            assert!(access.project_store(&path)?.active_packs()?.is_empty());
            if step == 2 && case == "replace" {
                crate::eval::approval_fixture(&access, &path, &version, true)?;
            }
            let allow = case != "deny" || step != 1;
            assert!(matches!(
                prompts.approve(&request.session, &request.id, &request.digest, allow),
                ActionResult::Done { .. }
            ));
            assert!(matches!(
                prompts.approve(&request.session, &request.id, &request.digest, true),
                ActionResult::Stale
            ));
            if !allow {
                break;
            }
        }
        assert_eq!(
            matches!(
                task.join().map_err(|_| "decision")?,
                ActionResult::Done { .. }
            ),
            case == "allow"
        );
    }
    let current = Desktop::new(access.clone()).knowledge(&project)?.data;
    assert!(current.packs[0].selected && !current.packs[0].proven);
    assert_eq!(current.packs[0].stage, "canary");
    assert!(current.packs[0].review.is_none());
    assert_eq!(access.project_store(&path)?.active_packs()?.len(), 1);
    let pack = &current.packs[0];
    let summary = pack.comparison.as_ref().ok_or("comparison")?;
    assert!(matches!(summary.behavior, PackBehavior::Verified));
    assert!(summary.observed > 0 && summary.observed == summary.planned);
    assert_eq!(
        (summary.baseline, summary.candidate),
        (summary.observed, summary.observed)
    );
    let progress = pack.trial.as_ref().ok_or("trial")?;
    assert_eq!(progress.triggered, 0);
    assert_eq!(progress.required, ievolve_store::packs::TRIAL_USES);
    for task in ["test_one", "test_one", "test_two"] {
        access.project_store(&path)?.record_pack_trial(
            &version.id,
            version.version,
            &version.content_sha,
            task,
        )?;
    }
    let current = Desktop::new(access.clone()).knowledge(&project)?.data;
    assert_eq!(current.packs[0].trial.as_ref().ok_or("trial")?.triggered, 2);
    assert!(current.packs[0].review.is_none());
    access.project_store(&path)?.record_pack_trial(
        &version.id,
        version.version,
        &version.content_sha,
        "test_three",
    )?;
    let current = desktop.knowledge(&project)?.data;
    assert_eq!(current.packs[0].review, Some(PackStep::Activate));
    assert!(matches!(
        desktop.act(Action::ManageKnowledge {
            project,
            revision: current.revision,
            change: KnowledgeChange::DisablePack {
                id: version.id,
                version: version.version
            }
        }),
        ActionResult::Done { .. }
    ));
    assert!(access.project_store(&path)?.active_packs()?.is_empty());
    Ok(())
}
