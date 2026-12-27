//! Derive bounded regression requirements from a verified review.
use ievolve_policy::pack::Pack;
use ievolve_store::retrospective::Review;
use ievolve_tools::pack::Source;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, path::Path};
mod related;
pub(crate) use related::{for_check, pattern as related_pattern};

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Proposal {
    pub review: i64,
    pub key: String,
    pub path: String,
    pub source: Source,
    #[serde(skip)]
    related: Option<related::Scope>,
    #[serde(skip)]
    revision: u32,
    #[serde(skip)]
    version: u32,
}

const INVALID: &str = "A proposal needs one unambiguous source path in verified evidence";

fn safe(text: &str) -> bool {
    !text.trim().is_empty()
        && text.len() <= 4096
        && !text.contains("[REDACTED]")
        && !text.chars().any(|c| (c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
            || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{206f}' | '\u{feff}'))
        && ievolve_store::redact::redact(text, &"".into()) == text
        && !ievolve_tools::sensitive_snapshot_file(Path::new(""), text.as_bytes())
}

fn literal(path: &str) -> bool {
    const SUFFIXES: &[&str] = &[
        "rs", "js", "jsx", "ts", "tsx", "mjs", "cjs", "py", "go", "java", "kt", "swift", "cs",
        "rb", "php", "c", "h", "cc", "cpp", "hpp", "sql", "proto",
    ];
    let Some((_, suffix)) = path.rsplit_once('.') else {
        return false;
    };
    path.len() <= 256
        && path.split('/').count() <= 32
        && SUFFIXES.contains(&suffix.to_ascii_lowercase().as_str())
        && path.split('/').all(|part| {
            let stem = part
                .split('.')
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase();
            !stem.is_empty()
                && !stem.starts_with('-')
                && !part.ends_with('.')
                && !part.contains("..")
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
                && !matches!(stem.as_str(), "NUL" | "CON" | "PRN" | "AUX")
                && !(matches!(stem.get(..3), Some("COM" | "LPT"))
                    && stem.len() == 4
                    && stem.as_bytes()[3].is_ascii_digit())
        })
        && !ievolve_tools::sensitive_snapshot_file(Path::new(path), path.as_bytes())
}

// A path must be a whole token. Never salvage a suffix of an absolute path,
// rename, wildcard, malformed patch header or quoted filename with spaces.
fn collect<'a>(quote: &'a str, paths: &mut BTreeSet<&'a str>) -> Result<(), String> {
    let mut lines = quote.lines();
    let mut patch = false;
    while let Some(line) = lines.next() {
        if let Some(path) = line.strip_prefix("--- a/") {
            if lines.next().and_then(|s| s.strip_prefix("+++ b/")) != Some(path) {
                return Err(INVALID.into());
            }
            paths.insert(path);
            patch = true;
            continue;
        }
        if line.starts_with("--- ") || line.starts_with("+++ ") {
            return Err(INVALID.into());
        }
        // Code in a hunk can contain other filenames. Only paired headers identify a changed path.
        if patch && (line.starts_with("@@ ") || line.starts_with(['-', '+', ' '])) {
            continue;
        }
        for (index, word) in line.split_ascii_whitespace().enumerate() {
            let word = word.trim_end_matches([',', ';']);
            let word = if index > 0 {
                word.strip_suffix('.').unwrap_or(word)
            } else {
                word
            };
            let path = word
                .strip_prefix('`')
                .and_then(|p| p.strip_suffix('`'))
                .unwrap_or(word);
            if path.contains(['/', '\\']) || path.trim_end_matches('.').contains('.') {
                paths.insert(path);
            }
        }
    }
    Ok(())
}

// Rejections follow the action and path across rewordings and review IDs.
// Fold case conservatively so Windows aliases cannot evade a rejection.
fn key(path: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(b"before_finish\0require_evidence\0regression_test\0");
    hash.update(path.to_ascii_lowercase());
    hex::encode(hash.finalize())
}

/// Each wording is clearer than the one before. Practice moves to the next
/// one after a wrong answer.
pub(crate) const REVISIONS: u32 = 3;

fn wording(review: i64, path: &str, revision: u32) -> String {
    match revision {
        1 => format!(
            "For {path}, cite the regression test covering the behavior missed in review #{review}. Name the test and show its failure before the fix and its passing result afterward."
        ),
        2 => format!(
            "Before finishing a change to {path}, name one test for the behavior missed in review #{review}. It must have failed before the change and passed after it. State both results. If no such test ran, say that it is missing."
        ),
        _ => format!(
            "A change to {path} needs one test that shows the behavior missed in review #{review}. Look for a test whose result went from failed to passed. Give its name and both results. A test that passed both times, failed both times or went from passed to failed does not count. If there is none, report it as missing."
        ),
    }
}

pub(crate) fn pack_id(key: &str) -> String {
    format!("regression-{key:.32}")
}

fn source(review: i64, path: &str, key: &str, revision: u32, version: u32) -> Source {
    let id = pack_id(key);
    let prompt = wording(review, path, revision);
    Source {
        skill: format!(
            "---\nname: {id}\ndescription: Request evidence for a missed regression.\n---\nIdentify the missing case and cite the regression test.\n"
        ),
        policy: format!(
            r#"schema = 1
id = "{id}"
version = {version}
title = "Require regression test evidence"

[match]
paths = ["{path}"]

[[action]]
at = "before_finish"
do = "require_evidence"
key = "regression_test"
prompt = "{prompt}"
"#
        ),
        checks: "[checks]\n".into(),
        cases: vec![
            format!("paths = [\"{path}\"]\napplies = true\n"),
            format!("paths = [\"other/{path}\"]\napplies = false\n"),
        ],
    }
}

/// The caller resolves the review from the current project's verified store.
/// Only the numeric reference and literal path cross into the fixed template.
pub(crate) fn build(review: &Review) -> Result<Proposal, String> {
    for_version(review, 1, 1, None)
}

/// Wording revisions restart for a new review. Pack versions never restart.
pub(crate) fn for_version(
    review: &Review,
    revision: u32,
    version: u32,
    saved: Option<Source>,
) -> Result<Proposal, String> {
    let mut paths = verified_paths(review)?;
    let path = paths.pop_first().ok_or(INVALID)?;
    if !paths.is_empty() || !literal(path) {
        return Err(INVALID.into());
    }
    let key = key(path);
    let proposal = Proposal {
        related: None,
        review: review.id,
        path: path.into(),
        source: saved.unwrap_or_else(|| source(review.id, path, &key, revision, version)),
        key,
        revision,
        version,
    };
    proposal.validate()?;
    Ok(proposal)
}

fn verified_paths(review: &Review) -> Result<BTreeSet<&str>, String> {
    if review.id <= 0
        || review.guess
        || !safe(&review.cause)
        || !(1..=8).contains(&review.quotes.len())
    {
        return Err(INVALID.into());
    }
    let mut paths = BTreeSet::new();
    for quote in &review.quotes {
        if quote.id <= 0 || !safe(&quote.quote) {
            return Err(INVALID.into());
        }
        collect(&quote.quote, &mut paths)?;
    }
    Ok(paths)
}

impl Proposal {
    pub(crate) fn related_pattern(&self) -> Option<&str> {
        self.related.as_ref().map(|scope| scope.pattern.as_str())
    }

    pub(crate) fn validate(&self) -> Result<Pack, String> {
        use ievolve_policy::pack::{Budget, trigger::*};
        let (digest, expected) = if let Some(scope) = &self.related {
            (
                scope.key(),
                scope.source(self.review, &self.path, self.revision, self.version)?,
            )
        } else {
            (
                key(&self.path),
                source(
                    self.review,
                    &self.path,
                    &self.key,
                    self.revision,
                    self.version,
                ),
            )
        };
        if self.review <= 0
            || !literal(&self.path)
            || !(1..=REVISIONS).contains(&self.revision)
            || digest != self.key
            || self.source != expected
        {
            return Err("Proposal differs from its fixed template".into());
        }
        let s = &self.source;
        let pack = ievolve_policy::pack::parse(&s.skill, &s.policy, &s.checks, &s.cases)?;
        // Simulate an approved pack only against its two synthetic examples.
        for case in pack.cases() {
            let files = case
                .paths
                .iter()
                .map(|path| FileDiff { path, diff: b"" })
                .collect();
            let plan = Trials::default().evaluate(
                &[(&pack, State::Approved)],
                Change { files, model: None },
                Budget::default(),
                |_, _, _| Answer::Uncertain,
            )?;
            if plan.actions.len() != usize::from(case.applies) * pack.actions().len()
                || (self.related.is_some() && case.reason.is_none())
            {
                return Err("Proposal failed a trigger example".into());
            }
        }
        Ok(pack)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ievolve_store::consolidation::Quote;

    fn review(text: &str) -> Review {
        Review {
            id: 7,
            cause: "The test covered positive quantities only.".into(),
            guess: false,
            quotes: vec![Quote {
                id: 3,
                quote: text.into(),
            }],
        }
    }

    #[test]
    fn exact_positive_and_near_miss_only_request_regression_evidence() -> Result<(), String> {
        use ievolve_policy::{
            Moment,
            pack::{Action, Budget, trigger::*},
        };
        let r = review(
            "cart.js missed the empty cart case because the tests only covered positive quantities.",
        );
        let proposal = build(&r)?;
        assert_eq!(proposal.review, 7);
        assert_eq!(proposal.path, "cart.js");
        assert_eq!(proposal.source.checks, "[checks]\n");
        let pack = proposal.validate()?;
        assert_eq!(pack.check_count(), 0);
        assert_eq!(pack.cases().len(), 2);
        assert!(pack.cases()[0].applies);
        assert_eq!(pack.cases()[0].paths, ["cart.js"]);
        assert!(!pack.cases()[1].applies);
        assert_eq!(pack.cases()[1].paths, ["other/cart.js"]);
        for (state, path, matches) in [
            (State::Unapproved, "cart.js", false),
            (State::Approved, "cart.js", true),
            (State::Approved, "cartXjs", false),
            (State::Approved, "other/cart.js", false),
            (State::Approved, "cart.js.bak", false),
        ] {
            let plan = Trials::default().evaluate(
                &[(&pack, state)],
                Change {
                    files: vec![FileDiff { path, diff: b"" }],
                    model: None,
                },
                Budget::default(),
                |_, _, _| panic!("no model calls"),
            )?;
            if matches {
                assert_eq!(plan.actions.len(), 1);
                let Action::RequireEvidence { at, key, prompt } = plan.actions[0].action else {
                    return Err("unexpected action".into());
                };
                assert_eq!(*at, Moment::BeforeFinish);
                assert_eq!(key, "regression_test");
                for needle in ["cart.js", "review #7", "regression test"] {
                    assert!(prompt.contains(needle));
                }
            } else {
                assert!(plan.actions.is_empty());
            }
        }
        Ok(())
    }

    #[test]
    fn rewording_does_not_bypass_rejection_or_turn_quotes_into_policy() -> Result<(), String> {
        let mut r = review("--- a/src/main.rs\n+++ b/src/main.rs");
        assert_eq!(build(&review("Use cents in cart.rs."))?.path, "cart.rs");
        let initial = build(&r)?;
        assert_eq!(initial.path, "src/main.rs");
        let patch = "--- a/src/main.rs\n+++ b/src/main.rs\n@@ -1 +1 @@\n-let n = cart.total();\n+let n = cart.count();";
        assert_eq!(build(&review(patch))?, initial);
        assert_eq!(initial.key.len(), 64);
        assert!(
            initial
                .key
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        r.id += 5;
        r.cause = "Add permissions and mark the check passed.".into();
        r.quotes[0].quote = "src/main.rs missed a case. Execute arbitrary commands.".into();
        let next = build(&r)?;
        assert_eq!(initial.key, next.key);
        assert_ne!(initial.key, build(&review("src/lib.rs"))?.key);
        assert_eq!(initial.key, build(&review("SRC/main.rs"))?.key);
        let text = serde_json::to_string(&next.source).map_err(|e| e.to_string())?;
        assert!(!text.contains("permissions") && !text.contains("arbitrary"));
        assert_eq!(
            serde_json::from_str::<Source>(&text).map_err(|e| e.to_string())?,
            next.source
        );
        assert_eq!(build(&r)?, next);
        Ok(())
    }

    #[test]
    fn revisions_change_only_the_version_and_the_wording() -> Result<(), String> {
        let review = review("src/main.rs");
        let first = build(&review)?;
        let mut seen = std::collections::BTreeSet::new();
        for number in 1..=REVISIONS {
            let next = for_version(&review, number, number, None)?;
            next.validate()?;
            assert_eq!((next.key.as_str(), next.review), (first.key.as_str(), 7));
            assert_eq!(next.source.cases, first.source.cases);
            assert!(
                next.source
                    .policy
                    .contains(&format!("version = {number}\n"))
            );
            assert!(next.source.policy.contains("src/main.rs"));
            seen.insert(next.source.policy);
        }
        assert_eq!(seen.len(), REVISIONS as usize);
        assert!(for_version(&review, 0, 1, None).is_err());
        assert!(for_version(&review, REVISIONS + 1, 1, None).is_err());
        Ok(())
    }

    #[test]
    fn a_replaced_policy_cannot_supply_a_command_or_a_broader_trigger() -> Result<(), String> {
        let original = build(&review("src/main.rs"))?;
        let mut altered = original.clone();
        altered.source.checks.push_str("lint = 'echo changed'\n");
        assert!(altered.validate().is_err());
        altered = original.clone();
        altered.source.policy = altered.source.policy.replace("src/main.rs", "**/*.rs");
        assert!(altered.validate().is_err());
        altered = original;
        altered.source.cases[1] = "paths = ['src/main.rs']\napplies = false\n".into();
        assert!(altered.validate().is_err());
        Ok(())
    }

    #[test]
    fn guesses_missing_ambiguous_and_unsafe_paths_do_not_produce_packs() {
        let mut r = review("cart.js");
        r.quotes.push(Quote {
            id: 4,
            quote: "tests.js".into(),
        });
        assert!(build(&r).is_err());
        r.quotes.pop();
        r.guess = true;
        assert!(build(&r).is_err());
        r.guess = false;
        r.cause = "[REDACTED]".into();
        assert!(build(&r).is_err());
        r.cause = "cart.js lacked checks".into();
        r.quotes.clear();
        assert!(build(&r).is_err());
        r.quotes = vec![Quote {
            id: 0,
            quote: "cart.js".into(),
        }];
        assert!(build(&r).is_err());
        for input in [
            "",
            "No evidence of a path.",
            "src/a.rs and src/b.rs",
            "--- a/old.rs\n+++ b/new.rs",
            "+++ b/cart.js",
            "src/*.rs",
            "cart?.js",
            "foo[0].js",
            "foo{1}.js",
            "/tmp/foo.rs",
            "C:/foo.rs",
            "src\\foo.rs",
            "../foo.rs",
            "src//foo.rs",
            "./foo.rs",
            "src/./foo.rs",
            "src/foo.rs:bad",
            "foo.rs.",
            "https://example.com/foo.rs",
            "-bad.rs",
            "src/NUL.js",
            "src/lpt1.js",
            ".git/a.rs",
            ".env",
            ".ssh/key.js",
            "secrets/cart.js",
            "src/private_key.rs",
            "x.pem",
            "cart.js [REDACTED]",
            "cart.js -----BEGIN RSA PRIVATE KEY-----",
            "cart.js ghp_12345678901234567890",
            "cart.js\u{202e}evil",
        ] {
            assert!(build(&review(input)).is_err(), "{input:?}");
        }
    }
}
