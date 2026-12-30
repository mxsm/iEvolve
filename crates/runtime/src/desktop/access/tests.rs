use super::*;
use crate::desktop::{Action, Prompts, test_client};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
type Test = std::result::Result<(), Box<dyn std::error::Error>>;

fn write_skill(path: &Path) -> Test {
    let root = path.join(".agents/skills/cart-rule");
    fs::create_dir_all(&root)?;
    fs::write(
        root.join("SKILL.md"),
        "---\nname: cart-rule\ndescription: Trial directory entry\n---\nUse the cart field.",
    )?;
    Ok(())
}

fn act(d: &Desktop, project: &str, rev: &str, change: AccessChange) -> ActionResult {
    d.act(Action::ManageAccess {
        project: project.into(),
        revision: rev.into(),
        change,
    })
}

#[test]
fn skill_modes_are_project_scoped_and_manual_skills_cannot_be_selected_by_a_model() -> Test {
    let temp = tempfile::tempdir()?;
    let a = test_client(temp.path());
    let path = temp.path().join("shop");
    let other = temp.path().join("other");
    write_skill(&path)?;
    write_skill(&other)?;
    let key = a.remember_project(&path)?;
    let second = a.remember_project(&other)?;
    let d = Desktop::new(a.clone());
    let before = d.project_access(&key)?.data;
    assert!(before.skills[0].bytes.is_some());
    let set = |project: &str, rev: &str, usage| {
        act(
            &d,
            project,
            rev,
            AccessChange::Skill {
                name: "cart-rule".into(),
                usage,
            },
        )
    };
    assert!(matches!(
        set(&second, &before.revision, Usage::Off),
        ActionResult::Stale
    ));
    assert!(matches!(
        set(&key, &before.revision, Usage::Manual),
        ActionResult::Done { .. }
    ));
    assert!(matches!(
        set(&key, &before.revision, Usage::Auto),
        ActionResult::Stale
    ));
    let after = Desktop::new(a.clone()).project_access(&key)?.data;
    assert!(matches!(after.skills[0].usage, Usage::Manual));
    let mut tools = vec![];
    assert!(
        a.skill_context(&path, None, "normal", &mut tools)?
            .is_empty()
    );
    assert!(tools.is_empty());
    assert!(a.is_skill(&path, "cart-rule"));
    let input = a.skill_context(&path, None, "/cart-rule demo", &mut tools)?;
    assert_eq!(input.len(), 1);
    assert!(input[0].contains("Use the cart field."));
    assert!(tools.is_empty());
    assert!(matches!(
        set(&key, &after.revision, Usage::Off),
        ActionResult::Done { .. }
    ));
    assert!(!a.is_skill(&path, "cart-rule"));
    assert!(
        a.skill_context(&path, None, "/cart-rule demo", &mut tools)?
            .is_empty()
    );
    assert!(
        a.skill_context(&other, None, "normal", &mut tools)?
            .join("")
            .contains("Trial directory entry")
    );
    let off = d.project_access(&key)?.data;
    assert!(matches!(
        set(&key, &off.revision, Usage::Auto),
        ActionResult::Done { .. }
    ));
    assert!(
        a.skill_context(&path, None, "normal", &mut vec![])?
            .join("")
            .contains("cart-rule")
    );
    Ok(())
}

#[test]
fn outbound_counts_match_the_log_and_a_local_downgrade_blocks_further_requests() -> Test {
    let temp = tempfile::tempdir()?;
    let a = test_client(temp.path());
    let path = temp.path().join("shop");
    fs::create_dir(&path)?;
    let key = a.remember_project(&path)?;
    let d = Desktop::new(a.clone());
    a.set(&path, true)?;
    let old = d.project_access(&key)?.data;
    for result in ["attempt", "attempt", "blocked"] {
        crate::egress::record(&a.consent, &path, "openai", "api.openai.com", result)?;
    }
    let view = d.project_access(&key)?.data;
    assert_eq!(view.connections.len(), 2);
    assert_eq!(
        view.connections
            .iter()
            .map(|r| r.count as usize)
            .sum::<usize>(),
        a.connections(&path)?.len()
    );
    assert_eq!(
        view.connections
            .iter()
            .find(|r| r.outcome == "blocked")
            .ok_or("blocked")?
            .count,
        1
    );
    assert!(matches!(
        act(&d, &key, &old.revision, AccessChange::Local),
        ActionResult::Done { .. }
    ));
    assert_eq!(a.egress(&path)?, crate::Settings::default());
    assert!(!a.check_consent(&path));
    assert!(
        a.model_audit(path.clone(), Some(crate::NativeProvider::OpenAi))("api.openai.com").is_err()
    );
    assert_eq!(a.connections(&path)?.len(), 3);
    Ok(())
}

#[test]
fn new_grants_require_host_disclosure_and_a_fresh_policy() -> Test {
    let temp = tempfile::tempdir()?;
    let a = test_client(temp.path());
    let path = temp.path().join("shop");
    fs::create_dir(&path)?;
    let key = a.remember_project(&path)?;
    let prompts = Prompts::default();
    let d = Desktop::new(a.clone()).with_prompts(prompts.clone());
    for (allow, change) in [(false, false), (true, true), (true, false)] {
        let rev = d.project_access(&key)?.data.revision;
        let client = d.clone();
        let project = key.clone();
        let task = std::thread::spawn(move || {
            act(
                &client,
                &project,
                &rev,
                AccessChange::Selected {
                    openai: true,
                    search: false,
                    domains: vec!["tools.example.org".into()],
                },
            )
        });
        let start = Instant::now();
        let prompt = loop {
            if let Some(r) = d.knowledge_review(&key)?.data {
                break r;
            }
            if task.is_finished() || start.elapsed() > Duration::from_secs(7) {
                return Err("prompt missing".into());
            }
            std::thread::sleep(Duration::from_millis(15));
        };
        assert!(prompt.facts.iter().any(
            |f| f.value.contains(crate::OPENAI_NOTICE) && f.value.contains("tools.example.org")
        ));
        assert!(!a.check_consent(&path));
        if change {
            a.configure_egress(
                &path,
                &crate::Settings {
                    level: crate::Level::Unrestricted,
                    ..Default::default()
                },
            )?;
        }
        assert!(matches!(
            prompts.approve(&prompt.session, &prompt.id, &prompt.digest, allow),
            ActionResult::Done { .. }
        ));
        let result = task.join().map_err(|_| "grant")?;
        assert_eq!(
            matches!(result, ActionResult::Done { .. }),
            allow && !change
        );
        assert_eq!(a.check_consent(&path), allow && !change);
    }
    let after = d.project_access(&key)?.data;
    assert!(matches!(
        act(
            &d,
            &key,
            &after.revision,
            AccessChange::RevokeDomain {
                domain: "tools.example.org".into()
            }
        ),
        ActionResult::Done { .. }
    ));
    assert!(a.egress(&path)?.domains.is_empty());
    assert!(!a.egress(&path)?.fetch);
    let revision = d.project_access(&key)?.data.revision;
    assert!(matches!(
        act(&d, &key, &revision, AccessChange::RevokeProvider),
        ActionResult::Done { .. }
    ));
    assert!(!a.check_consent(&path));
    Ok(())
}

#[tokio::test]
async fn an_already_loaded_skill_tool_obeys_revocation_even_for_scripts() -> Test {
    let temp = tempfile::tempdir()?;
    let a = test_client(temp.path());
    let path = temp.path().join("shop");
    fs::create_dir(&path)?;
    let skills = temp.path().join("state/skills/cart-rule");
    fs::create_dir_all(skills.join("scripts"))?;
    fs::write(
        skills.join("SKILL.md"),
        "---\nname: cart-rule\ndescription: Trial script skill\n---\nUse a script.",
    )?;
    fs::write(skills.join("scripts/count.py"), "print(1)")?;
    let project = a.remember_project(&path)?;
    let d = Desktop::new(a.clone());
    let mut tools = vec![];
    a.skill_context(&path, None, "ordinary task", &mut tools)?;
    let tool = tools.first().ok_or("auto tool")?;
    let call = |name: &str| -> std::result::Result<ievolve_core::ToolCall, serde_json::Error> {
        serde_json::from_value(
            serde_json::json!({"call_id":"l1","name":"load_skill","arguments":{"name":name}}),
        )
    };
    assert!(tool.run(&call("cart-rule")?).await?.ok);
    assert!(tool.run(&call("cart-rule/scripts/count.py")?).await?.ok);
    let rev = d.project_access(&project)?.data.revision;
    assert!(matches!(
        act(
            &d,
            &project,
            &rev,
            AccessChange::Skill {
                name: "cart-rule".into(),
                usage: Usage::Manual
            }
        ),
        ActionResult::Done { .. }
    ));
    assert!(!tool.run(&call("cart-rule")?).await?.ok);
    assert!(!tool.run(&call("cart-rule/scripts/count.py")?).await?.ok);
    Ok(())
}

#[test]
fn a_memory_decision_cannot_cover_a_different_set_of_entries() -> Test {
    let root = tempfile::tempdir()?;
    let a = test_client(root.path());
    let path = root.path().join("shop");
    fs::create_dir(&path)?;
    let project = a.remember_project(&path)?;
    a.memory_command(&path, "/remember Keep the old field")?;
    let prompts = Prompts::default();
    let d = Desktop::new(a.clone()).with_prompts(prompts.clone());
    let rev = d.project_access(&project)?.data.revision;
    let client = d.clone();
    let key = project.clone();
    let task = std::thread::spawn(move || {
        act(
            &client,
            &key,
            &rev,
            AccessChange::Selected {
                openai: true,
                search: false,
                domains: vec![],
            },
        )
    });
    let mut seen = String::new();
    for step in 0..2 {
        let start = Instant::now();
        let request = loop {
            if let Some(r) = d.knowledge_review(&project)?.data
                && r.id != seen
            {
                break r;
            }
            if task.is_finished() || start.elapsed() > Duration::from_secs(8) {
                return Err("missing decision".into());
            }
            std::thread::sleep(Duration::from_millis(15));
        };
        if step == 1 {
            assert_eq!(a.older_memories(&path)?, 1);
            a.memory_command(&path, "/memory local 1")?;
            a.set(&path, false)?;
            a.memory_command(&path, "/remember Another field")?;
            a.set(&path, true)?;
            assert_eq!(a.older_memories(&path)?, 1);
        }
        assert!(matches!(
            prompts.approve(&request.session, &request.id, &request.digest, true),
            ActionResult::Done { .. }
        ));
        seen = request.id;
    }
    assert!(matches!(
        task.join().map_err(|_| "sharing")?,
        ActionResult::Stale
    ));
    assert_eq!(a.older_memories(&path)?, 1);
    Ok(())
}
