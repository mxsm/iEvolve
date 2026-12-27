use super::*;
use crate::pack::trigger::*;

fn change<'a>(paths: &'a [String], diff: &'a [u8], model: Option<&'a str>) -> Change<'a> {
    Change {
        files: paths.iter().map(|path| FileDiff { path, diff }).collect(),
        model,
    }
}

#[test]
fn only_three_of_eight_scenarios_ask_a_question() -> Result<(), String> {
    use Outcome::*;
    use State::*;
    let pack = read(POLICY)?;
    let mut trials = Trials::default();
    let mut requests = 0;
    for (file, state, answer, reason, outcome) in [
        (
            "api/messages/order.proto",
            Approved,
            None,
            Reason::Path,
            Apply,
        ),
        (
            "internal/logs/event.proto",
            Approved,
            None,
            Reason::Excluded,
            Skip,
        ),
        (
            "tests/messages/sample.proto",
            Approved,
            None,
            Reason::Excluded,
            Skip,
        ),
        (
            "api/a.rs",
            Approved,
            Some(Answer::Yes),
            Reason::Answer(Answer::Yes),
            Apply,
        ),
        (
            "api/b.rs",
            Approved,
            Some(Answer::No),
            Reason::Answer(Answer::No),
            Skip,
        ),
        (
            "api/c.rs",
            Approved,
            Some(Answer::Uncertain),
            Reason::Answer(Answer::Uncertain),
            Ask,
        ),
        ("order.proto", Unapproved, None, Reason::Unapproved, Skip),
        ("order.proto", Disabled, None, Reason::Disabled, Skip),
    ] {
        let paths = [file.to_owned()];
        let call = change(&paths, file.as_bytes(), Some("sample-model"));
        let plan = trials.evaluate(
            &[(&pack, state)],
            call,
            Budget::default(),
            |q, diff, model| {
                assert_eq!(model, "sample-model");
                assert!(q.contains("public message"));
                assert_eq!(diff.len(), 1);
                assert_eq!(diff[0].diff, file.as_bytes());
                requests += 1;
                assert!(answer.is_some());
                answer.unwrap_or(Answer::Uncertain)
            },
        )?;
        let record = trials.records().last().ok_or("missing decision")?;
        assert_eq!(record.id, pack.id());
        assert_eq!(record.version, 1);
        assert_eq!((record.reason, record.outcome), (reason, outcome), "{file}");
        assert_eq!(plan.actions.is_empty(), outcome != Apply);
        assert_eq!(plan.extra, Budget::default());
    }
    assert_eq!(requests, 3);
    assert_eq!(trials.records().len(), 8);
    Ok(())
}

#[test]
fn answers_follow_the_question_diff_and_model_within_one_project() -> Result<(), String> {
    let a = read(POLICY)?;
    let b = read(&POLICY.replace("public message", "public event"))?;
    let paths = ["other.rs".into()];
    let mut trials = Trials::default();
    let mut requests = 0;
    for (pack, diff, model, cached) in [
        (&a, "first diff", "m1", false),
        (&a, "first diff", "m1", true),
        (&a, "second diff", "m1", false),
        (&a, "first diff", "m2", false),
        (&b, "first diff", "m1", false),
        (&a, "first diff", "m1", true),
    ] {
        let call = change(&paths, diff.as_bytes(), Some(model));
        trials.evaluate(
            &[(pack, State::Approved)],
            call,
            Budget::default(),
            |_, _, _| {
                requests += 1;
                Answer::Uncertain
            },
        )?;
        let record = trials.records().last().ok_or("missing decision")?;
        assert_eq!(record.cached, cached);
        assert_eq!(record.outcome, Outcome::Ask);
        let saved = serde_json::to_string(&trials).map_err(|e| e.to_string())?;
        assert!(!saved.contains(diff) && !saved.contains("public message"));
        trials = serde_json::from_str(&saved).map_err(|e| e.to_string())?;
    }
    assert_eq!(requests, 4);
    let mut other = Trials::default();
    other.evaluate(
        &[(&a, State::Approved)],
        change(&paths, b"first diff", Some("m1")),
        Budget::default(),
        |_, _, _| Answer::No,
    )?;
    assert_eq!(other.records()[0].outcome, Outcome::Skip);
    assert!(!other.records()[0].cached);
    Ok(())
}

#[test]
fn combine_restrictions_in_order_under_one_shared_cap() -> Result<(), String> {
    let original = read(POLICY)?;
    let second = parse(
        &SKILL.replace("external-message-compat", "another"),
        &POLICY
            .replace("external-message-compat", "another")
            .replace("max = 2", "max = 0")
            .replace("version = 1", "version = 2\npriority = 7")
            .replace("4000", "4294967295"),
        CHECKS,
        &cases(),
    )?;
    let cap = Budget {
        extra_tokens: 5000,
        extra_seconds: 200,
    };
    let mut trials = Trials::default();
    for packs in [[&original, &second], [&second, &original]] {
        let paths = ["tests/messages/example.proto".into(), "public.proto".into()];
        let plan = trials.evaluate(
            &packs.map(|pack| (pack, State::Approved)),
            change(&paths, b"patch", None),
            cap,
            |_, _, _| panic!("path match"),
        )?;
        assert_eq!(plan.extra, cap);
        assert_eq!(plan.retry_limit, Some(0));
        let selected: Vec<_> = plan
            .actions
            .iter()
            .map(|item| (item.action.moment(), item.pack.version()))
            .collect();
        use crate::Moment::*;
        assert_eq!(
            selected,
            [
                (RunStart, 1),
                (RunStart, 2),
                (BeforeFirstWrite, 1),
                (BeforeFirstWrite, 2),
                (OnFailure, 2),
                (BeforeFinish, 1),
                (BeforeFinish, 2)
            ]
        );
    }
    assert_eq!(trials.records().len(), 4);
    Ok(())
}

#[test]
fn path_and_uncertainty_rules_do_not_consult_an_absent_model() -> Result<(), String> {
    let mut trials = Trials::default();
    for (mode, outcome) in [
        ("apply", Outcome::Apply),
        ("skip", Outcome::Skip),
        ("ask", Outcome::Ask),
    ] {
        let pack = read(&POLICY.replace("\"ask\"", &format!("\"{mode}\"")))?;
        let inputs = [(&pack, State::Approved)];
        let paths = ["other.rs".into(), "internal/event.proto".into()];
        trials.evaluate(
            &inputs,
            change(&paths, b"diff", None),
            Budget::default(),
            |_, _, _| panic!("no model"),
        )?;
        let record = trials.records().last().ok_or("missing decision")?;
        assert_eq!(
            (record.reason, record.outcome),
            (Reason::NoModel, Outcome::Ask)
        );
        trials.evaluate(
            &inputs,
            change(&paths, b"diff", Some("model")),
            Budget::default(),
            |_, _, _| Answer::Uncertain,
        )?;
        assert_eq!(trials.records().last().map(|r| r.outcome), Some(outcome));
    }
    Ok(())
}
#[test]
fn no_question_no_match_and_invalid_paths_never_spend_or_prompt() -> Result<(), String> {
    let policy = POLICY
        .lines()
        .filter(|line| !line.starts_with("question ="))
        .collect::<Vec<_>>()
        .join("\n");
    let pack = read(&policy)?;
    let mut trials = Trials::default();
    let inputs = [(&pack, State::Approved)];
    let paths = ["src/lib.rs".into()];
    let plan = trials.evaluate(
        &inputs,
        change(&paths, b"diff", Some("model")),
        pack.budget(),
        |_, _, _| panic!("no question"),
    )?;
    assert_eq!(trials.records()[0].reason, Reason::NoMatch);
    assert_eq!(plan.extra, Budget::default());
    assert!(plan.actions.is_empty());
    let unsafe_paths = ["../api.proto".into()];
    assert!(
        trials
            .evaluate(
                &inputs,
                change(&unsafe_paths, b"x", None),
                pack.budget(),
                |_, _, _| panic!()
            )
            .is_err()
    );
    assert_eq!(trials.records().len(), 1);
    Ok(())
}

#[test]
fn mixed_changes_never_disclose_excluded_content() -> Result<(), String> {
    let pack = read(POLICY)?;
    let mut trials = Trials::default();
    let input = Change {
        files: vec![
            FileDiff {
                path: "internal/order.proto",
                diff: b"private diff",
            },
            FileDiff {
                path: "src/lib.rs",
                diff: b"public diff",
            },
        ],
        model: Some("model"),
    };
    trials.evaluate(
        &[(&pack, State::Approved)],
        input,
        Budget::default(),
        |_, diff, _| {
            assert_eq!(diff.len(), 1);
            assert_eq!(diff[0].path, "src/lib.rs");
            assert_eq!(diff[0].diff, b"public diff");
            Answer::No
        },
    )?;
    assert_eq!(trials.records()[0].outcome, Outcome::Skip);
    Ok(())
}

#[test]
fn sample_cases_match_without_a_model_and_ambiguous_versions_are_rejected() -> Result<(), String> {
    let pack = read(POLICY)?;
    let mut trials = Trials::default();
    for case in pack.cases() {
        let call = change(&case.paths, b"", None);
        trials.evaluate(
            &[(&pack, State::Approved)],
            call,
            Budget::default(),
            |_, _, _| panic!("no model"),
        )?;
        let result = trials.records().last().ok_or("missing decision")?;
        assert_eq!(
            result.outcome,
            if case.applies {
                Outcome::Apply
            } else {
                Outcome::Skip
            }
        );
    }
    let paths = ["other.rs".into()];
    let call = change(&paths, b"not approved", Some("model"));
    assert!(
        trials
            .evaluate(
                &[(&pack, State::Approved), (&pack, State::Disabled)],
                call,
                Budget::default(),
                |_, _, _| panic!("ambiguous versions")
            )
            .is_err()
    );
    assert_eq!(trials.records().len(), pack.cases().len());
    Ok(())
}

#[test]
fn path_rules_follow_the_host_case_convention() -> Result<(), String> {
    let pack = read(POLICY)?;
    let mut trials = Trials::default();
    let paths = ["INTERNAL/data.proto".into()];
    trials.evaluate(
        &[(&pack, State::Approved)],
        change(&paths, b"change", None),
        Budget::default(),
        |_, _, _| panic!(),
    )?;
    assert_eq!(
        trials.records()[0].reason,
        if cfg!(windows) {
            Reason::Excluded
        } else {
            Reason::Path
        }
    );
    Ok(())
}
