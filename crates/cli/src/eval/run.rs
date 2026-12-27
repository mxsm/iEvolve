use super::{RunRequest, USAGE, number, value};
use crate::question::{ModelFlags, micros};
use ievolve_runtime::{
    LOCAL_MODEL, Selection,
    eval::{Arm, RunPreview},
};
use std::ffi::OsString;

const USD: u64 = 1_000_000;

pub(super) fn request(mut args: &[OsString]) -> Result<RunRequest, &'static str> {
    if let [flag, id] = args
        && flag == "--resume"
    {
        return if id == "latest" {
            Ok(RunRequest::Latest)
        } else {
            Ok(RunRequest::Resume(number(id)?))
        };
    }
    let mut model = ModelFlags::default();
    let mut arms = None;
    let mut budget = None;
    while let [flag, arg, rest @ ..] = args {
        match flag.to_str() {
            Some(name @ ("--model" | "--effort")) => model.set(name, arg).map_err(|_| USAGE)?,
            Some("--arms") if arms.is_none() => {
                arms = Some(match value(arg)? {
                    "B,D" => vec![Arm::B, Arm::D],
                    "A,B,C,D" => vec![Arm::A, Arm::B, Arm::C, Arm::D],
                    _ => return Err(USAGE),
                });
            }
            Some("--max-usd") if budget.is_none() => {
                budget = Some(
                    micros(value(arg)?)
                        .filter(|n| *n <= 1000 * USD)
                        .ok_or(USAGE)?,
                );
            }
            _ => return Err(USAGE),
        }
        args = rest;
    }
    if !args.is_empty() {
        return Err(USAGE);
    }
    let selection = model
        .resolve(|| Ok(Selection::default()))
        .map_err(|_| USAGE)?
        .unwrap_or_default();
    Ok(RunRequest::New {
        arms: arms.unwrap_or_else(|| vec![Arm::B, Arm::D]),
        selection,
        budget: budget.unwrap_or(USD),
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
    format!(
        "{action} with the native evaluator for pack {} v{}. Benefit {}. Evaluation cannot activate a pack.\n\
         Model {} with effort {}. {provider} can receive holdout goals, working files, command output, selected memory and pack instructions.\n\
         Arms {arms}. Requested attempts {}. Per-attempt ceiling USD {}.\n\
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
    use crate::eval::{Command, parse};
    use ievolve_runtime::select;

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
            let args = ["run", "cart"]
                .into_iter()
                .chain(flags.iter().copied())
                .map(OsString::from)
                .collect::<Vec<_>>();
            assert_eq!(
                parse(&args)?,
                Command::Run(
                    "cart",
                    RunRequest::New {
                        arms,
                        selection,
                        budget
                    }
                )
            );
        }
        Ok(())
    }

    #[test]
    fn resume_accepts_only_latest_or_a_positive_run_number_without_overrides()
    -> Result<(), &'static str> {
        let args = ["run", "cart", "--resume", "9223372036854775807"].map(OsString::from);
        assert_eq!(
            parse(&args)?,
            Command::Run("cart", RunRequest::Resume(i64::MAX))
        );
        let latest = ["run", "cart", "--resume", "latest"].map(OsString::from);
        assert_eq!(parse(&latest)?, Command::Run("cart", RunRequest::Latest));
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
            let args = ["run", "cart", "--resume", id].map(OsString::from);
            assert_eq!(parse(&args), Err(USAGE));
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
                assert_eq!(parse(&args.map(OsString::from)), Err(USAGE));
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
            let args = ["run", "cart", "--max-usd", amount].map(OsString::from);
            assert_eq!(parse(&args), Err(USAGE));
        }
        for arms in [
            "", "D", "A,D", "D,B", "B,D,D", "B, D", "b,d", "A,B,C", "A,B,C,D,",
        ] {
            let args = ["run", "cart", "--arms", arms].map(OsString::from);
            assert_eq!(parse(&args), Err(USAGE));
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
            let args = args.iter().map(OsString::from).collect::<Vec<_>>();
            assert_eq!(parse(&args), Err(USAGE));
        }
    }

    #[test]
    fn consent_discloses_costs_model_scope_and_irreversible_use() {
        let mut preview = RunPreview {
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
