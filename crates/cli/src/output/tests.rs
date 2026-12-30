use super::*;
use ievolve_core::Check;

fn printer(format: Format, attended: bool) -> Printer {
    Printer {
        format,
        file: None,
        attended,
        report: Report::default(),
        reply: String::new(),
        complete: false,
        unpriced: false,
        tools: HashMap::new(),
    }
}

fn text(text: &str) -> AgentEvent {
    AgentEvent::Text(text.into())
}

fn usage(usd_micros: Option<u64>) -> AgentEvent {
    AgentEvent::Usage {
        tokens: Usage {
            input: 10,
            output: 2,
            ..Usage::default()
        },
        usd_micros,
    }
}

fn started(id: &str, effects: Vec<Effect>) -> AgentEvent {
    AgentEvent::ToolStarted {
        id: id.into(),
        name: "tool".into(),
        effects,
    }
}

fn checked(verdict: Verdict) -> CheckResult {
    CheckResult {
        evidence: None,
        check: Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "Tests".into(),
            command: "npm test".into(),
        },
        started_ms: 0,
        duration_ms: 1840,
        verdict,
        output: r#"{"exit":1,"output":"setup\nFAIL cart\n"}"#.into(),
    }
}

fn lines(printer: &mut Printer, events: &[AgentEvent]) -> Vec<String> {
    events.iter().flat_map(|e| printer.observe(e)).collect()
}

#[test]
fn only_the_last_complete_reply_is_the_answer() {
    let mut printer = printer(Format::Text, true);
    let progress = lines(
        &mut printer,
        &[
            AgentEvent::Session { id: "a1".into() },
            text("Let me "),
            text("look."),
            usage(Some(5)),
            started("1", vec![Effect::Read("cart.js".into())]),
            AgentEvent::ToolFinished {
                id: "1".into(),
                ok: true,
            },
            started(
                "2",
                vec![Effect::Execute {
                    program: "npm".into(),
                    args: vec!["test".into()],
                }],
            ),
            AgentEvent::ToolFinished {
                id: "2".into(),
                ok: false,
            },
            text("lost"),
            AgentEvent::Discarded,
            text("It returns \x1b[31m0.\n"),
            usage(Some(7)),
        ],
    );
    assert_eq!(
        progress,
        [
            "Session a1",
            "Let me look.",
            "• Read cart.js",
            "• Run npm test",
            "  Did not succeed: Run npm test",
            "The reply was interrupted. Trying again.",
        ]
    );
    let (answer, lines) = printer.settle(Ok(()), false);
    assert_eq!(answer.as_deref(), Some("It returns \\u{1b}[31m0."));
    assert!(lines.is_empty());
    assert_eq!(printer.report.status, "completed");
    assert_eq!(printer.report.usage.input, 20);
    assert_eq!(printer.report.usd_micros, Some(12));
}

#[test]
fn an_unverified_change_explains_the_failure() {
    for (code, checks, expected) in [
        ("not_verified", vec![], "no check is configured"),
        (
            "not_verified",
            vec![checked(Verdict::NotVerified)],
            "could not run",
        ),
        (
            "verification_failed",
            vec![checked(Verdict::Failed)],
            "a check failed",
        ),
    ] {
        let mut printer = printer(Format::Text, true);
        let mut events = vec![text("Fixed."), usage(None)];
        let failed = checks.iter().any(|c| c.verdict == Verdict::Failed);
        events.extend(checks.iter().cloned().map(AgentEvent::Checked));
        // The model answers again after it sees the failed checks.
        events.push(text("Fixed it."));
        events.push(AgentEvent::Summary {
            changed: vec!["cart.js".into()],
            checks,
            verdict: Verdict::NotVerified,
        });
        let progress = lines(&mut printer, &events).join("\n");
        assert!(progress.contains("Changed: cart.js"));
        assert_eq!(
            progress.contains("Failed: Tests (1.8 s)\n  FAIL cart"),
            failed
        );
        let (answer, lines) = printer.settle(Err(code), false);
        assert_eq!(answer.as_deref(), Some("Fixed it."));
        assert!(lines.join("\n").contains(expected), "{lines:?}");
        assert_eq!(printer.report.status, "failed");
        assert_eq!(printer.report.error.as_deref(), Some(code));
        assert_eq!(printer.report.usd_micros, None);
    }
}

#[test]
fn a_passed_check_keeps_the_answer() {
    let mut printer = printer(Format::Text, true);
    let events = [
        text("Fixed."),
        usage(Some(1)),
        AgentEvent::Checked(checked(Verdict::Passed)),
    ];
    assert_eq!(lines(&mut printer, &events), ["Passed: Tests (1.8 s)"]);
    assert_eq!(printer.settle(Ok(()), false).0.as_deref(), Some("Fixed."));
}

#[test]
fn a_partial_reply_is_not_an_answer() {
    let mut printer = printer(Format::Text, true);
    lines(&mut printer, &[text("The first")]);
    let (answer, lines) = printer.settle(Err("interrupted"), true);
    assert_eq!(answer, None);
    assert_eq!(lines, ["The first", "The reply above is incomplete."]);
    assert_eq!(printer.report.status, "interrupted");
}

#[test]
fn refused_requests_are_reported_when_nobody_can_answer() {
    let request = AgentEvent::ApprovalRequested {
        request: "Replace \"cart.js\"\nBefore None".into(),
        effects: vec![Effect::Unknown],
    };
    for format in [Format::Text, Format::Json] {
        let shown = lines(&mut printer(format, false), std::slice::from_ref(&request));
        assert_eq!(
            shown,
            ["Not allowed without a terminal to ask in: Replace \"cart.js\""]
        );
        assert!(lines(&mut printer(format, true), std::slice::from_ref(&request)).is_empty());
    }
    // A result object keeps progress out of standard error.
    assert!(lines(&mut printer(Format::Json, false), &[started("1", vec![])]).is_empty());
}

#[test]
fn json_formats_keep_their_shape() -> Result<(), Box<dyn std::error::Error>> {
    let mut printer = printer(Format::Json, false);
    let events = [
        AgentEvent::Session { id: "a1".into() },
        text("Done."),
        usage(Some(3)),
        AgentEvent::Summary {
            changed: vec!["cart.js".into()],
            checks: vec![],
            verdict: Verdict::Passed,
        },
    ];
    let mut out = Vec::new();
    for event in &events {
        printer.observe(event);
        write_line(&mut out, event)?;
    }
    // Scripts read these lines. New kinds may be added, but these must not change.
    assert_eq!(
        String::from_utf8(out)?,
        r#"{"Session":{"id":"a1"}}
{"Text":"Done."}
{"Usage":{"tokens":{"input":10,"cached":0,"cache_write":0,"output":2,"reasoning":0},"usd_micros":3}}
{"Summary":{"changed":["cart.js"],"checks":[],"verdict":"passed"}}
"#
    );
    printer.settle(Ok(()), false);
    assert_eq!(
        serde_json::to_string(&printer.report)?,
        r#"{"session":"a1","status":"completed","answer":"Done.","changed":["cart.js"],"checks":[],"verdict":"passed","usage":{"input":10,"cached":0,"cache_write":0,"output":2,"reasoning":0},"usd_micros":3,"error":null}"#
    );
    Ok(())
}

#[test]
fn text_and_json_keep_the_original_failure_and_publication_separate()
-> Result<(), serde_json::Error> {
    let observation = |verdict| ievolve_core::CheckObservation {
        started_ms: 1,
        duration_ms: 2,
        verdict,
    };
    let mut check = checked(Verdict::Failed);
    check.evidence = Some(Box::new(ievolve_core::CheckEvidence {
        baseline: "before".into(),
        snapshot: "after".into(),
        inputs_sha256: "a".repeat(64),
        original: Some(observation(Verdict::Failed)),
        candidate: observation(Verdict::Passed),
        files: Some(Box::new(ievolve_core::JudgingFiles {
            changed: vec!["cart.test.js".into()],
            ..Default::default()
        })),
    }));
    let mut printer = printer(Format::Text, true);
    let changed = vec!["cart.test.js".into()];
    let message = lines(
        &mut printer,
        &[
            AgentEvent::Checked(check.clone()),
            AgentEvent::Publication(ievolve_core::Publication {
                applied: changed.clone(),
                ..Default::default()
            }),
            AgentEvent::Summary {
                changed,
                checks: vec![check],
                verdict: Verdict::Failed,
            },
        ],
    )
    .join("\n");
    assert!(message.contains("Original tests Failed · Proposed tests Passed"));
    assert!(message.contains("already changed on disk"));
    let report = serde_json::to_value(&printer.report)?;
    assert_eq!(report["publication"]["applied"][0], "cart.test.js");
    assert_eq!(
        report["checks"][0]["evidence"]["original"]["verdict"],
        "failed"
    );
    Ok(())
}
