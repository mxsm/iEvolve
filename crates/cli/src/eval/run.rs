use crate::{
    args::{EvalRun, ResumedRun, usage},
    question::explicit_model,
};
use ievolve_runtime::{
    LOCAL_MODEL, Selection,
    eval::{Arm, RunPreview, RunRequest},
};

const USD: u64 = 1_000_000;

pub(super) fn request(run: &EvalRun) -> Result<RunRequest, clap::Error> {
    match run.resume {
        Some(ResumedRun::Latest) => return Ok(RunRequest::Latest),
        Some(ResumedRun::Id(id)) => return Ok(RunRequest::Resume(id)),
        None => {}
    }
    let budget = run.max_usd.unwrap_or(USD);
    if budget > 1000 * USD {
        return Err(usage("--max-usd cannot exceed 1000"));
    }
    Ok(RunRequest::New {
        arms: match run.arms.as_deref() {
            Some("A,B,C,D") => vec![Arm::A, Arm::B, Arm::C, Arm::D],
            _ => vec![Arm::B, Arm::D],
        },
        selection: explicit_model(&run.model, &Selection::default().model)?.unwrap_or_default(),
        budget,
    })
}

pub(super) fn dollars(amount: u64) -> String {
    format!("{}.{:06}", amount / USD, amount % USD)
}

pub(super) fn notice(preview: &RunPreview) -> String {
    let (action, usage) = match preview.resume {
        Some(id) => (
            format!("Resume comparison #{id}"),
            "Retrying missing attempts permanently consumes an extra use of each affected holdout. Unstarted attempts use the original allocation.",
        ),
        None => (
            "Start a comparison".into(),
            "Starting permanently consumes one use of each selected holdout, even if interrupted.",
        ),
    };
    let provider = if preview.model == LOCAL_MODEL {
        "Local Ollama"
    } else {
        "OpenAI (api.openai.com)"
    };
    let arms = preview
        .arms
        .iter()
        .map(|arm| format!("{arm:?}"))
        .collect::<Vec<_>>()
        .join(",");
    let design = ievolve_runtime::eval::pairing_notice(&preview.pairs);
    let retries = preview.retry_attempts;
    format!(
        "{action} with the native evaluator for pack {} v{}. Benefit {}. Evaluation cannot activate a pack.\n\
         Model {} with effort {}. {provider} can receive holdout goals, working files, command output, selected memory and pack instructions.\n\
         Arms {arms}. Requested attempts {} including {retries} retries. Per-attempt ceiling USD {}.\n\
         {design}\n\
         Comparison cap USD {}. Remaining USD {}. Spending upper bound USD {}.\n\
         {usage} Each pack ID can use a holdout at most three times across all versions. Reimporting a task cannot reset the limit.\n\
         The original 72-hour window includes pauses. An interrupted request, unavailable check or exhausted limit leaves a missing result.\n\
         If a crash leaves charges uncertain, the full attempt ceiling stays reserved and the evaluator skips automatic retries.",
        preview.pack.escape_debug(),
        preview.version,
        preview.effect_claim.escape_debug(),
        preview.model.escape_debug(),
        preview.effort.escape_debug(),
        preview.runs,
        dollars(preview.per_run),
        dollars(preview.budget),
        dollars(preview.remaining),
        dollars(preview.upper_bound),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{args::Eval, eval::parsed};
    use ievolve_runtime::select;

    fn requested(args: &[&str]) -> Result<RunRequest, Box<dyn std::error::Error>> {
        match parsed(args)? {
            Eval::Run(run) if run.pack == "cart" => Ok(request(&run)?),
            _ => Err("expected a comparison of cart".into()),
        }
    }

    #[test]
    fn default_and_explicit_comparisons_use_exact_total_limits()
    -> Result<(), Box<dyn std::error::Error>> {
        let pair = [Arm::B, Arm::D];
        for (flags, arms, selection, budget) in [
            (&[][..], pair.to_vec(), Selection::default(), 1_000_000),
            (
                &[
                    "--max-usd",
                    "0.000001",
                    "--model",
                    LOCAL_MODEL,
                    "--arms",
                    "B,D",
                ],
                pair.to_vec(),
                select(LOCAL_MODEL, None)?,
                1,
            ),
            (
                &[
                    "--arms",
                    "A,B,C,D",
                    "--effort",
                    "low",
                    "--max-usd",
                    "12.034567",
                    "--model",
                    "gpt-6-luna",
                ],
                vec![Arm::A, Arm::B, Arm::C, Arm::D],
                select("gpt-6-luna", Some("low"))?,
                12_034_567,
            ),
            (
                &["--effort", "high", "--max-usd", "1000"],
                pair.to_vec(),
                select(&Selection::default().model, Some("high"))?,
                1_000_000_000,
            ),
        ] {
            assert_eq!(
                requested(&[&["run", "cart"], flags].concat())?,
                RunRequest::New {
                    arms,
                    selection,
                    budget
                }
            );
        }
        Ok(())
    }

    #[test]
    fn resume_accepts_only_latest_or_a_positive_run_number_without_overrides()
    -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(
            requested(&["run", "cart", "--resume", "9223372036854775807"])?,
            RunRequest::Resume(i64::MAX)
        );
        assert_eq!(
            requested(&["run", "cart", "--resume", "latest"])?,
            RunRequest::Latest
        );
        for id in [
            "0",
            "-1",
            "+1",
            " 1",
            "1.0",
            "9223372036854775808",
            "１",
            "",
            "LATEST",
            "last",
        ] {
            assert!(
                requested(&["run", "cart", "--resume", id]).is_err(),
                "{id:?}"
            );
        }
        for (flag, value) in [
            ("--arms", "B,D"),
            ("--max-usd", "1"),
            ("--model", LOCAL_MODEL),
            ("--effort", "none"),
            ("--resume", "2"),
        ] {
            for args in [
                ["run", "cart", "--resume", "1", flag, value],
                ["run", "cart", flag, value, "--resume", "1"],
                ["run", "cart", "--resume", "latest", flag, value],
                ["run", "cart", flag, value, "--resume", "latest"],
            ] {
                assert!(requested(&args).is_err(), "{args:?}");
            }
        }
        Ok(())
    }

    #[test]
    fn malformed_limits_arms_models_and_unattended_flags_never_fall_back_to_defaults() {
        for amount in [
            "0",
            "0.0000001",
            "-1",
            "+1",
            "1e3",
            "NaN",
            "1.",
            "1000.000001",
            "18446744073709551616",
        ] {
            assert!(requested(&["run", "cart", "--max-usd", amount]).is_err());
        }
        for arms in [
            "", "D", "A,D", "D,B", "B,D,D", "B, D", "b,d", "A,B,C", "A,B,C,D,",
        ] {
            assert!(requested(&["run", "cart", "--arms", arms]).is_err());
        }
        for args in [
            &["run"][..],
            &["run", ""],
            &["run", "--yes"],
            &["run", "cart", "--yes"],
            &["run", "cart", "--approve", "yes"],
            &["run", "cart", "--resume"],
            &["run", "cart", "--max-usd"],
            &["run", "cart", "--max-usd", "1", "--max-usd", "2"],
            &["run", "cart", "--arms", "B,D", "--arms", "A,B,C,D"],
            &["run", "cart", "--model", "private-path"],
            &["run", "cart", "--model", LOCAL_MODEL, "--effort", "high"],
            &[
                "run",
                "cart",
                "--model",
                LOCAL_MODEL,
                "--model",
                "gpt-6-luna",
            ],
            &["run", "cart", "--effort", "low", "--effort", "high"],
        ] {
            assert!(requested(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn consent_discloses_costs_model_scope_and_irreversible_use() {
        let mut preview = RunPreview {
            pairs: ievolve_runtime::eval::Pairing {
                planned: 4,
                observed: 0,
                missing: 4,
                non_ties: 0,
                best_p_value: 0.0625,
                threshold: 0.05,
                attainable: false,
                stopping_rule: ievolve_runtime::eval::StoppingRule::AllArmsV1,
            },
            retry_attempts: 2,
            pack: "cart".into(),
            version: 7,
            model: "gpt-6-luna".into(),
            effort: "low".into(),
            arms: vec![Arm::B, Arm::D],
            runs: 12,
            per_run: 10_001,
            budget: 1_000_000,
            remaining: 902_345,
            upper_bound: 120_012,
            resume: Some(43),
            effect_claim: "unproven".into(),
        };
        let text = notice(&preview);
        for field in [
            "cart",
            "v7",
            "unproven",
            "native",
            "gpt-6-luna",
            "low",
            "B,D",
            "4 distinct tasks",
            "0.0625",
            "2 retries",
            "cannot reach",
            "12",
            "43",
            "0.010001",
            "1.000000",
            "0.902345",
            "0.120012",
            "72",
            "missing",
            "holdout",
            "OpenAI",
            "extra use",
            "interrupted",
        ] {
            assert!(text.contains(field), "missing {field} in {text}");
        }
        preview.resume = None;
        preview.model = LOCAL_MODEL.into();
        preview.effort = "none".into();
        preview.pack = "cart\x1b[2J\n".into();
        let text = notice(&preview);
        assert!(text.contains("Ollama") && !text.contains("OpenAI"));
        assert!(!text.contains('\x1b'));
        assert!(!text.contains("extra use"));
    }
}
