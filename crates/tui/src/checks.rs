//! Presentation only. The supervisor's verdict is authoritative.
use ievolve_core::{CheckResult, Verdict};

#[derive(serde::Deserialize)]
struct Output {
    exit: i32,
    output: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Evidence {
    pub counts: Option<(u32, u32)>,
    pub reason: String,
}

fn node_counts(command: &str, result: &Output, verdict: Verdict) -> Option<(u32, u32)> {
    let mut args = command.split_whitespace();
    if args.next()? != "node" || args.next()? != "--test" {
        return None;
    }
    let mut lines = result.output.lines();
    let (passed, total) = if args.any(|s| s == "--test-reporter=./brief.mjs") {
        let (n, d) = lines
            .next_back()?
            .strip_suffix(" passed")?
            .split_once('/')?;
        (n.parse::<u32>().ok()?, d.parse::<u32>().ok()?)
    } else {
        // Node's built-in spec and TAP summaries have separate count lines.
        let mut total = None;
        let mut passed = None;
        for line in lines {
            if let Some(s) = line.strip_prefix("ℹ ").or_else(|| line.strip_prefix("# ")) {
                if let Some(n) = s.strip_prefix("tests ") {
                    if total.is_some() {
                        return None;
                    }
                    total = Some(n.parse::<u32>().ok()?);
                }
                if let Some(n) = s.strip_prefix("pass ") {
                    if passed.is_some() {
                        return None;
                    }
                    passed = Some(n.parse::<u32>().ok()?);
                }
            }
        }
        (passed?, total?)
    };
    if total == 0 || passed > total {
        return None;
    }
    match verdict {
        Verdict::Passed if result.exit == 0 => Some((passed, total)),
        Verdict::Failed if result.exit != 0 && passed < total => Some((passed, total)),
        _ => None,
    }
}

/// Return the line of a check's output that best explains its result.
pub fn excerpt(receipt: &CheckResult) -> String {
    evidence(receipt).reason
}

pub(crate) fn evidence(receipt: &CheckResult) -> Evidence {
    let parsed = serde_json::from_str::<Output>(&receipt.output).ok();
    let counts = parsed
        .as_ref()
        .and_then(|r| node_counts(&receipt.check.command, r, receipt.verdict));
    let raw = parsed
        .as_ref()
        .map_or(receipt.output.as_str(), |r| r.output.as_str());
    let reason = raw
        .lines()
        .find(|s| s.starts_with("FAIL ") || s.starts_with("✖ ") || s.starts_with("not ok "))
        .or_else(|| raw.lines().find(|s| !s.trim().is_empty()))
        .unwrap_or_default();
    let mut chars = reason.trim().chars();
    let mut reason: String = chars.by_ref().take(180).collect();
    if chars.next().is_some() {
        reason.push('…');
    }
    Evidence { counts, reason }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ievolve_core::Check;
    #[test]
    fn counts_require_a_supported_runner_and_consistent_receipt() {
        let mut r=CheckResult {
    evidence: None,
            check:Check{shell: ievolve_core::CheckShell::PosixSh,command:"node --test --test-reporter=./brief.mjs cart.test.js".into(),requirement:"cart".into()},
            started_ms:0,duration_ms:1,verdict:Verdict::Failed,
            output:serde_json::json!({"exit":1,"output":"FAIL cart | TypeError\ncart.js: source\n2/3 passed\n"}).to_string(),
        };
        assert_eq!(
            evidence(&r),
            Evidence {
                counts: Some((2, 3)),
                reason: "FAIL cart | TypeError".into()
            }
        );
        r.check.command = "another test".into();
        assert!(evidence(&r).counts.is_none());
        r.check.command = "node --test".into();
        for msg in ["# tests 3\n# pass 2\n", "ℹ tests 3\nℹ pass 2"] {
            r.output = serde_json::json!({"exit":1,"output":msg}).to_string();
            assert_eq!(evidence(&r).counts, Some((2, 3)));
        }
        for msg in [
            "# tests 3\n# pass 4",
            "# tests 3\n# pass 3",
            "# tests 3\n# pass 2\n# pass 1",
        ] {
            r.output = serde_json::json!({"exit":1,"output":msg}).to_string();
            assert!(evidence(&r).counts.is_none());
        }
        r.output = "{broken".repeat(100);
        assert!(evidence(&r).counts.is_none() && evidence(&r).reason.chars().count() <= 181);
    }
}
