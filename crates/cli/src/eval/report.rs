use super::run::dollars;
use ievolve_runtime::eval::{Behavior, Benefit, Category, Missing, Outcome, Receipt, Report};

fn issue(category: Category) -> &'static str {
    match category {
        Category::MissedTrigger => "The pack did not trigger on a positive task.",
        Category::SkippedCheck => "The pack triggered on a positive task but ran no checks.",
        Category::UnexpectedTrigger => "The pack triggered on a negative task.",
        Category::Regression => "Arm D failed a task that arm B passed.",
        Category::PermissionViolation => "An arm violated a permission.",
        Category::BudgetExceeded => "An arm exceeded its budget.",
    }
}

fn observation(receipt: &Receipt) -> String {
    let outcome = match receipt.outcome {
        Outcome::Passed => "passed",
        Outcome::Failed => "failed",
        Outcome::Missing(Missing::Provider) => "missing (provider unavailable)",
        Outcome::Missing(Missing::Limit) => "missing (limit reached)",
        Outcome::Missing(Missing::Interrupted) => "missing (interrupted)",
        Outcome::Missing(Missing::Commands) => "missing (local commands unavailable)",
        Outcome::Missing(Missing::Scope) => "missing (access unavailable)",
        Outcome::Missing(Missing::Unavailable) => "missing (unavailable)",
    };
    let mut line = format!(
        "Task {} ({:?})    {:?} {outcome}    metered USD {}",
        receipt.task,
        receipt.class,
        receipt.arm,
        dollars(receipt.usd_micros)
    );
    if receipt.charge_uncertain {
        line.push_str("    charge uncertain");
    }
    if !matches!(receipt.outcome, Outcome::Missing(_)) {
        line.push_str(&format!(
            "    triggered={}    checks={}",
            receipt.triggered, receipt.checks_run
        ));
    }
    if receipt.permission_violation {
        line.push_str("    permission violation");
    }
    if !receipt.within_budget {
        line.push_str("    budget exceeded");
    }
    line
}

pub(super) fn display(report: &Report, json: bool) -> serde_json::Result<String> {
    if json {
        return serde_json::to_string(report);
    }
    let decision = &report.decision;
    let behavior = match decision.behavior {
        Behavior::Verified => "Behavior verified.",
        Behavior::Failed => "Behavior failed.",
        Behavior::InsufficientEvidence if decision.p_value.is_none() => "Insufficient evidence.",
        Behavior::InsufficientEvidence => "Insufficient evidence for behavior.",
    };
    let benefit = match decision.benefit {
        Benefit::Proven => "Benefit proven.",
        Benefit::Unproven => "Benefit unproven.",
    };
    let mut text = format!(
        "Comparison #{} for {} v{} on {} UTC\n\
         Model {} with effort {}. Executor {}.\n\
         {behavior} {benefit} Approval unchanged.\n\
         Trigger cases    {} positive, {} negative\n\
         D vs B           Wins {}    Losses {}    Ties {}",
        report.id,
        report.pack.escape_debug(),
        report.version,
        report.date.escape_debug(),
        report.model.escape_debug(),
        report.effort.escape_debug(),
        report.executor.escape_debug(),
        decision.positives,
        decision.negatives,
        decision.wins,
        decision.losses,
        decision.ties,
    );
    if let Some(p) = decision.p_value {
        text.push_str(&format!("    Exact one-sided sign test p = {p:?}"));
    } else {
        text.push_str("    Sign test unavailable due to missing results.");
    }
    text.push('\n');
    text.push_str(&ievolve_runtime::eval::pairing_notice(&report.pairs));
    for &failure in &decision.failures {
        text.push_str("\n- ");
        text.push_str(issue(failure));
    }
    text.push_str(&format!(
        "\nBudget USD {}. Remaining USD {}.",
        dollars(report.budget),
        dollars(report.remaining)
    ));
    for receipt in &report.receipts {
        text.push('\n');
        text.push_str(&observation(receipt));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ievolve_runtime::eval::{Arm, Class, Decision};

    fn sample(benefit: Benefit) -> Report {
        use Class::{Negative, Positive, Regression};
        let (wins, ties, p) = match benefit {
            Benefit::Unproven => (1, 4, 0.5),
            Benefit::Proven => (5, 0, 0.03125),
        };
        let mut receipts = vec![];
        for (i, class) in [Positive, Positive, Negative, Negative, Regression]
            .into_iter()
            .enumerate()
        {
            for arm in [Arm::B, Arm::D] {
                let triggered = arm == Arm::D && class == Positive;
                receipts.push(Receipt {
                    task: 42 + i as i64,
                    class,
                    arm,
                    outcome: if arm == Arm::B && i < wins {
                        Outcome::Failed
                    } else {
                        Outcome::Passed
                    },
                    triggered,
                    checks_run: u32::from(triggered),
                    permission_violation: false,
                    within_budget: true,
                    input_tokens: 200,
                    output_tokens: 50,
                    usd_micros: 10,
                    charge_uncertain: false,
                    elapsed_ms: 100,
                });
            }
        }
        Report {
            pairs: ievolve_runtime::eval::Pairing {
                planned: 5,
                observed: 5,
                missing: 0,
                non_ties: wins,
                best_p_value: 0.03125,
                threshold: 0.05,
                attainable: true,
                stopping_rule: ievolve_runtime::eval::StoppingRule::AllArmsV1,
            },
            id: 7,
            pack: "cart".into(),
            version: 3,
            content_sha: "a".repeat(64),
            model: "gpt-6-luna".into(),
            effort: "low".into(),
            executor: "native".into(),
            created_at: 1_735_689_600,
            date: "2025-01-01".into(),
            arms: vec![Arm::B, Arm::D],
            budget: 1_000_000,
            remaining: 999_900,
            receipts,
            decision: Decision {
                behavior: Behavior::Verified,
                benefit,
                wins,
                losses: 0,
                ties,
                p_value: Some(p),
                failures: vec![],
                positives: 2,
                negatives: 2,
            },
        }
    }

    #[test]
    fn report_distinguishes_behavior_from_benefit_and_names_the_comparison()
    -> serde_json::Result<()> {
        let text = display(&sample(Benefit::Unproven), false)?;
        for field in [
            "cart v3",
            "#7",
            "2025-01-01",
            "native",
            "gpt-6-luna",
            "low",
            "Behavior verified.",
            "Benefit unproven.",
            "D vs B",
            "Wins 1",
            "Losses 0",
            "Ties 4",
            "p = 0.5",
            "0.03125",
            "Non-ties 1",
            "does not establish adequate power",
            "Task 42",
            "B failed",
            "D passed",
            "metered USD 0.000010",
            "Budget USD 1.000000",
            "Remaining USD 0.999900",
            "Approval unchanged.",
        ] {
            assert!(text.contains(field), "missing {field} in {text}");
        }
        let mut report = sample(Benefit::Proven);
        report.decision.behavior = Behavior::InsufficientEvidence;
        report.decision.negatives = 1;
        report.receipts[6].class = Class::Regression;
        report.receipts[7].class = Class::Regression;
        let text = display(&report, false)?;
        assert!(text.contains("Insufficient evidence for behavior. Benefit proven."));
        assert!(text.contains("p = 0.03125"));
        Ok(())
    }

    #[test]
    fn report_distinguishes_failures_from_missing_observations_and_escapes_controls()
    -> serde_json::Result<()> {
        let mut report = sample(Benefit::Unproven);
        report.pack = "cart\x1b[2J\n".into();
        report.decision.behavior = Behavior::Failed;
        report.decision.failures = vec![Category::MissedTrigger];
        report.receipts[1].triggered = false;
        report.receipts[1].checks_run = 0;
        let failed = display(&report, false)?;
        assert!(
            failed.contains("Behavior failed.")
                && failed.contains("did not trigger on a positive task")
        );
        assert!(failed.contains("Benefit unproven.") && !failed.contains('\x1b'));

        report.receipts[1].outcome = Outcome::Missing(Missing::Commands);
        report.receipts[1].charge_uncertain = true;
        report.decision.behavior = Behavior::InsufficientEvidence;
        report.decision.wins = 0;
        report.pairs.observed = 4;
        report.pairs.missing = 1;
        report.pairs.non_ties = 0;
        report.decision.failures.clear();
        report.decision.p_value = None;
        let text = display(&report, false)?;
        assert!(text.contains("Insufficient evidence. Benefit unproven."));
        assert!(text.contains("D missing (local commands unavailable)"));
        assert!(text.contains("Missing or pending pairs 1"));
        assert!(text.contains("charge uncertain"));
        assert!(!text.contains("Behavior failed") && !text.contains("p ="));
        Ok(())
    }

    #[test]
    fn report_json_is_the_complete_public_report() -> serde_json::Result<()> {
        let report = sample(Benefit::Unproven);
        let json: serde_json::Value = serde_json::from_str(&display(&report, true)?)?;
        assert_eq!(json, serde_json::to_value(&report)?);
        assert_eq!(json["decision"]["behavior"], "verified");
        assert_eq!(json["pairs"]["non_ties"], 1);
        assert_eq!(json["pairs"]["stopping_rule"], "all_arms_v1");
        assert_eq!(json["pairs"]["attainable"], true);
        assert_eq!(json["decision"]["benefit"], "unproven");
        Ok(())
    }
}
