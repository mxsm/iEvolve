use super::*;
use ievolve_policy::{
    Moment,
    pack::{Action, Budget, trigger::*},
};
use ievolve_store::consolidation::Quote;

const COMMAND: &str = "python3 -B -m unittest tests.test_compatibility";

fn check() -> Check {
    Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "Read old orders".into(),
        command: COMMAND.into(),
    }
}

fn review(text: &str) -> Review {
    Review {
        id: 19,
        cause: "The old reader expects the original fields.".into(),
        guess: false,
        quotes: vec![Quote {
            id: 2,
            quote: text.into(),
        }],
    }
}

#[test]
fn an_untagged_pack_cannot_capture_a_powershell_receipt() {
    let cited = review("messages/order.py broke compatibility.");
    let mut source = check();
    source.shell = ievolve_core::CheckShell::PowerShell;
    assert!(for_check(&cited, &source, 1, 1, None).is_err());
}

#[test]
fn a_verified_path_covers_siblings_but_never_a_subtree() -> Result<(), String> {
    let cited = review("messages/order.py broke compatibility.");
    let plan = for_check(&cited, &check(), 1, 1, None)?;
    assert_eq!(plan.related_pattern(), Some("messages/*.py"));
    let pack = plan.validate()?;
    assert_eq!(pack.command("regression"), Some(COMMAND));
    assert_eq!(pack.cases().len(), 2);
    assert!(
        pack.cases()
            .iter()
            .all(|c| c.reason.as_ref().is_some_and(|s| !s.is_empty()))
    );
    for (path, applies) in [
        ("messages/order.py", true),
        ("messages/cancel.py", true),
        ("messages/cancel.rs", false),
        ("other/cancel.py", false),
        ("messages/internal/trace.py", false),
    ] {
        let decision = Trials::default().evaluate(
            &[(&pack, State::Approved)],
            Change {
                files: vec![FileDiff { path, diff: b"" }],
                model: None,
            },
            Budget::default(),
            |_, _, _| panic!("no model"),
        )?;
        if applies {
            assert_eq!(decision.actions.len(), 2);
            assert!(matches!(
                decision.actions[0].action,
                Action::RequireEvidence {
                    at: Moment::BeforeFirstWrite,
                    ..
                }
            ));
            assert!(matches!(
                decision.actions[1].action,
                Action::RunCheck {
                    at: Moment::BeforeFinish,
                    ..
                }
            ));
        } else {
            assert!(decision.actions.is_empty());
        }
    }
    Ok(())
}

#[test]
fn scope_and_command_are_reconstructed_instead_of_trusting_a_saved_policy() -> Result<(), String> {
    let cited = review("messages/a.py and messages/b.py both lost support.");
    let first = for_check(&cited, &check(), 1, 1, None)?;
    let saved = first.source.clone();
    assert_eq!(
        first,
        for_check(&cited, &check(), 1, 1, Some(saved.clone()))?
    );
    let other = for_check(&review("messages/c.py lost support."), &check(), 2, 2, None)?;
    assert_eq!(first.key, other.key);
    assert_ne!(first.source, other.source);
    for pattern in [
        "**",
        "**/*.py",
        "messages/**",
        "other/*.py",
        "*.py",
        "messages/*.txt",
    ] {
        let mut changed = saved.clone();
        changed.policy = changed.policy.replace("messages/*.py", pattern);
        assert!(for_check(&cited, &check(), 1, 1, Some(changed)).is_err());
    }
    let mut changed = saved.clone();
    changed.checks = changed.checks.replace(COMMAND, "python3 alternate.py");
    assert!(for_check(&cited, &check(), 1, 1, Some(changed)).is_err());
    let mut changed = saved;
    changed.cases.pop();
    assert!(for_check(&cited, &check(), 1, 1, Some(changed)).is_err());
    Ok(())
}

#[test]
fn incompatible_paths_guesswork_and_nonportable_commands_are_ineligible() {
    for text in [
        "messages/*.py",
        "**",
        "messages/a.rs other/b.rs",
        "a.py messages/b.py",
        "messages/a.rs messages/b.py",
        "messages/run.sh",
        "../messages/a.py",
        "holdouts/order.py",
        "C:/work/order.py",
    ] {
        assert!(
            for_check(&review(text), &check(), 1, 1, None).is_err(),
            "{text}"
        );
    }
    let mut cited = review("messages/order.py");
    for cmd in [
        "",
        "python3 tests.py; exit 0",
        "cat ../secret",
        "python3 /tmp/test.py",
        "python3 C:\\private\\test.py",
        "python3\nwhoami",
        "echo $TOKEN",
        "python3 holdouts/test.py",
    ] {
        let mut supplied = check();
        supplied.command = cmd.into();
        assert!(for_check(&cited, &supplied, 1, 1, None).is_err());
    }
    cited.guess = true;
    assert!(for_check(&cited, &check(), 1, 1, None).is_err());
}
