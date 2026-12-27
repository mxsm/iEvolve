use super::*;
mod scenarios;

macro_rules! example {
    ($file:literal) => {
        include_str!(concat!(
            "../../../../examples/packs/external-message-compat/",
            $file
        ))
    };
}
const POLICY: &str = example!("policy.toml");
const CHECKS: &str = example!("checks.toml");
const SKILL: &str = example!("SKILL.md");

fn cases() -> [String; 2] {
    [
        example!("cases/public.toml").into(),
        example!("cases/internal.toml").into(),
    ]
}

fn read(input: &str) -> Result<Pack, String> {
    parse(SKILL, input, CHECKS, &cases())
}

#[test]
fn check_sample_without_approving_its_command() -> Result<(), String> {
    let pack = read(POLICY)?;
    assert_eq!(pack.id(), "external-message-compat");
    assert_eq!(pack.version(), 1);
    assert_eq!(pack.check_count(), 1);
    assert_eq!(pack.cases().len(), 2);
    Ok(())
}

#[test]
fn case_reasons_are_optional_and_preserve_text_up_to_512_bytes() -> Result<(), String> {
    let mut inputs = cases();
    let reason = "é".repeat(256);
    inputs[1].push_str(&format!("\nreason = '{reason}'"));
    let pack = parse(SKILL, POLICY, CHECKS, &inputs)?;
    assert_eq!(pack.cases()[0].reason, None);
    assert_eq!(pack.cases()[1].reason.as_deref(), Some(reason.as_str()));
    Ok(())
}

#[test]
fn case_reasons_reject_invalid_text_and_unknown_fields() {
    for field in [
        "reason = '   '".to_owned(),
        r#"reason = "first\nsecond""#.to_owned(),
        format!("reason = '{}x'", "é".repeat(256)),
        "reason = true".to_owned(),
        "reason = 'valid'\nunknown = 'untrusted-value'".to_owned(),
    ] {
        let mut inputs = cases();
        inputs[0].push_str(&format!("\n{field}"));
        assert!(parse(SKILL, POLICY, CHECKS, &inputs).is_err(), "{field}");
    }
}

#[test]
fn refuse_authority_changes_inline_commands_and_unknown_keys() {
    for (key, reason) in [
        ("permissions", "permissions"),
        ("acceptance", "acceptance"),
        ("command", "command"),
        ("unknown", "unknown field"),
    ] {
        let line = format!("{key} = \"untrusted-value\"\n");
        for input in [
            format!("{line}{POLICY}"),
            POLICY.replace("max = 2", &format!("{line}max = 2")),
        ] {
            let error = read(&input).err().unwrap_or_default();
            assert!(error.contains(reason), "{key} {error}");
            assert!(!error.contains("untrusted-value"));
        }
    }
}

#[test]
fn reject_unknown_moments_actions_and_missing_checks() {
    for (from, to, expected) in [
        ("before_finish", "after_publish", "moment"),
        ("run_check", "mark_passed", "action"),
        ("replay-old-messages", "absent", "missing check"),
        ("before_finish", "run_start", "moment"),
        ("report_unknown", "report_passed", "invalid"),
    ] {
        let error = read(&POLICY.replace(from, to)).err().unwrap_or_default();
        assert!(error.contains(expected), "{from} {error}");
    }
}

#[test]
fn reject_ambiguous_examples_and_untrusted_metadata() {
    let mut repeated = cases();
    repeated[0] = format!("paths = {:?}\napplies = true", vec!["x.proto"; 65]);
    assert!(parse(SKILL, POLICY, CHECKS, &repeated).is_err());
    let mut bad = cases();
    bad[1] = bad[0].replace("true", "false");
    assert!(parse(SKILL, POLICY, CHECKS, &bad).is_err());
    assert!(parse(SKILL, POLICY, CHECKS, &cases()[..1]).is_err());
    bad[1] = "paths = [\"../private\"]\napplies = false".into();
    assert!(parse(SKILL, POLICY, CHECKS, &bad).is_err());
    for skill in [
        SKILL.replace("name:", "allowed-tools: shell\nname:"),
        SKILL.replace("external-message-compat", "other"),
        SKILL.lines().take(4).collect::<Vec<_>>().join("\n"),
    ] {
        assert!(parse(&skill, POLICY, CHECKS, &cases()).is_err());
    }
    for checks in [
        "[checks]\nx = \"a\"",
        "[checks]\nreplay-old-messages = \" \"",
        "[checks]\nreplay-old-messages = { command = 'tool', approved = true }",
    ] {
        assert!(parse(SKILL, POLICY, checks, &cases()).is_err());
    }
    for input in [
        POLICY.replace("**/*.proto", "[bad"),
        POLICY.replace("**/*.proto", "../private"),
        POLICY.replace("schema = 1", "schema = 2"),
        POLICY.replace("version = 1", "version = 0"),
        POLICY.replace("question =", "question = 'one'\nquestion ="),
    ] {
        assert!(read(&input).is_err());
    }
}
