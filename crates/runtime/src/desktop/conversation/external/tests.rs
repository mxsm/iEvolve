//! Substitute only the worker transport. Verification and publication use the real sandbox and journal.
use super::*;
use crate::desktop::{CheckOutcome, Prompts, test_client};
use std::{fs, time::Instant};

#[test]
#[ignore = "independent verification of example proposals in the real sandbox"]
fn an_external_proposal_needs_a_pass_and_a_second_live_decision()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    for (who, valid, accept) in [
        (ExecutorId::Dsh, true, true),
        (ExecutorId::Codex, true, true),
        (ExecutorId::Pi, true, true),
        (ExecutorId::Pi, false, false),
        (ExecutorId::Dsh, true, false),
    ] {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("cart");
        fs::create_dir(&path)?;
        fs::write(
            path.join("cart.js"),
            include_str!("../../../../../../tests/fixtures/js-cart/cart.js"),
        )?;
        let path = path.canonicalize()?;
        let access = test_client(temp.path());
        access
            .credentials
            .save(crate::access::NAME, &"example-credential".into())?;
        let project = access.remember_project(&path)?;
        let prompts = Prompts::default();
        let desktop = Desktop::new(access.clone()).with_prompts(prompts.clone());
        let launch = Launch {
            project,
            path: path.clone(),
            goal: "Write the quantity field".into(),
            who,
            installation: "isolated test transport".into(),
            context: Context {
                ask: true,
                ..Default::default()
            },
            required: vec![Check {
                requirement: "Record the quantity field".into(),
                command: "grep -x quantity field.txt".into(),
            }],
            optional: vec![],
        };
        let ActionResult::Done{session:Some(id)}=desktop.launch_worker(launch, move |access,path,task,owner| {
            if !owner.approve(&json!({"operation":"launch","checks":task.checks})) {
                return Err(io::Error::other("Launch denied"));
            }
            owner.progress(&json!({"sessionUpdate":"agent_message_chunk","content":{"text":"<button>Apply</button>"}}));
            crate::agents::dsh::example_proposal(access, path, task, who.key(), valid)
        })? else {return Err("start".into())};
        let mut first: Option<String> = None;
        let deadline = Instant::now() + Duration::from_secs(45);
        let mut reviewed = false;
        while desktop.tasks.running(&id) {
            assert!(Instant::now() < deadline, "worker did not finish");
            if let Some(request) = prompts.approval() {
                assert!(!path.join("field.txt").exists());
                assert!(matches!(
                    prompts.approve(&id, &request.id, "invalid", true),
                    ActionResult::Stale
                ));
                let allow = if let Some(ref previous) = first {
                    assert!(valid && !reviewed);
                    assert!(matches!(
                        prompts.approve(&id, &request.id, previous, true),
                        ActionResult::Stale
                    ));
                    assert!(
                        request
                            .facts
                            .iter()
                            .any(|f| f.value.contains("field.txt") && f.value.contains("quantity"))
                    );
                    reviewed = true;
                    accept
                } else {
                    let data = desktop.session(&id)?.data.data;
                    assert_eq!(data.who, who);
                    assert_eq!(data.can_control, Some(false));
                    assert_eq!(data.can_interrupt, Some(true));
                    first = Some(request.digest.clone());
                    true
                };
                assert!(matches!(
                    prompts.approve(&id, &request.id, &request.digest, allow),
                    ActionResult::Done { .. }
                ));
                assert!(matches!(
                    prompts.approve(&id, &request.id, &request.digest, allow),
                    ActionResult::Stale
                ));
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(first.is_some());
        assert_eq!(reviewed, valid);
        let data = Desktop::new(access).session(&id)?.data.data;
        assert_eq!(data.who, who);
        assert_eq!(data.can_interrupt, Some(false));
        assert_eq!(data.checks.passed, u32::from(valid));
        assert_eq!(data.checks.total, 1);
        assert!(matches!(
            (valid, data.verdict),
            (true, Some(CheckOutcome::Passed)) | (false, Some(CheckOutcome::Failed))
        ));
        assert_eq!(path.join("field.txt").exists(), accept);
        if accept {
            assert_eq!(fs::read_to_string(path.join("field.txt"))?, "quantity\n");
        }
    }
    Ok(())
}
