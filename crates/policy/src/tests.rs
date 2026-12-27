use super::*;

#[test]
fn six_exact_moments_round_trip() {
    for (name, moment) in [
        ("run_start", Moment::RunStart),
        ("before_first_write", Moment::BeforeFirstWrite),
        ("before_tool", Moment::BeforeTool),
        ("after_tool", Moment::AfterTool),
        ("on_failure", Moment::OnFailure),
        ("before_finish", Moment::BeforeFinish),
    ] {
        assert_eq!(name.parse(), Ok(moment));
        assert_eq!(moment.as_str(), name);
    }
    for name in [
        "",
        "RunStart",
        "before_tool ",
        "grant",
        "approve",
        "check_passed",
    ] {
        assert!(name.parse::<Moment>().is_err());
    }
}

#[test]
fn later_decisions_cannot_release_a_block_or_replace_a_check() -> Result<(), Invalid> {
    let mut rules = Restrictions::default();
    for decision in [
        Decision::AddCheck("format".into()),
        Decision::Block("Do not edit generated files".into()),
        Decision::Allow,
        Decision::AddCheck("compat".into()),
        Decision::Block("Other".into()),
        Decision::AddCheck("format".into()),
    ] {
        rules.apply(decision, |name| matches!(name, "format" | "compat"))?;
    }
    assert_eq!(rules.blocked(), Some("Do not edit generated files"));
    assert_eq!(rules.checks().collect::<Vec<_>>(), ["compat", "format"]);
    Ok(())
}

#[test]
fn checks_are_only_references_to_declared_names() {
    let mut rules = Restrictions::default();
    assert!(valid_name("cart_format-v1"));
    assert!(
        rules
            .apply(Decision::AddCheck("missing".into()), |_| false)
            .is_err()
    );
    for bad in [
        "".into(),
        "../x".into(),
        "cargo test".into(),
        "x;true".into(),
        "x".repeat(65),
    ] {
        assert!(rules.apply(Decision::AddCheck(bad), |_| true).is_err());
    }
    for bad in [
        " ".into(),
        "x\nPassed".into(),
        "\u{1b}[0m".into(),
        "x\u{202e}".into(),
        "x".repeat(1025),
    ] {
        assert!(rules.apply(Decision::Block(bad), |_| false).is_err());
    }
    assert_eq!(rules.checks().count(), 0);
    assert!(rules.blocked().is_none());
}

#[test]
fn filter_uses_typed_file_effects_and_directory_boundaries() -> Result<(), Invalid> {
    let edit = Filter::new(Some("edit".into()), Some("src/".into()))?;
    let file = Filter::new(None, Some("src/cart.rs".into()))?;
    let write = Effect::Write("src/cart.rs".into());
    assert!(edit.matches(Some("edit"), &[Effect::Unknown, write.clone()]));
    assert!(file.matches(Some("read"), &[Effect::Read("src/cart.rs".into())]));
    assert!(!edit.matches(Some("write"), std::slice::from_ref(&write)));
    assert!(!edit.matches(None, &[]));
    assert!(!edit.matches(Some("edit"), &[Effect::Write("src2/cart.rs".into())]));
    assert!(!edit.matches(Some("edit"), &[Effect::Write("src/../../outside".into())]));
    assert!(!file.matches(Some("read"), &[Effect::Read("src/cart.rs.tmp".into())]));
    assert!(!file.matches(
        Some("shell"),
        &[Effect::Execute {
            program: "cat".into(),
            args: vec!["src/cart.rs".into()]
        }]
    ));
    assert!(Filter::new(None, None)?.matches(None, &[]));
    assert!(Filter::new(Some("shell".into()), None)?.matches(Some("shell"), &[Effect::Unknown]));
    Ok(())
}

#[test]
fn selectors_do_not_accept_ambiguous_paths() {
    for path in [
        "",
        "../x",
        ".",
        "./src",
        "/tmp",
        "a//b",
        "a/../b",
        "a//",
        "C:/a",
        "src\\cart.rs",
        "src/\n",
    ] {
        assert!(Filter::new(None, Some(path.into())).is_err(), "{path:?}");
    }
    assert!(Filter::new(Some("shell *".into()), None).is_err());
}
