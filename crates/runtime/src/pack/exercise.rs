//! Two fixed, offline practice tasks. Project files are treated only as bytes.
use super::proposal::Proposal;
use ievolve_store::StoreError;
use std::path::Path;

pub(crate) struct Exercise {
    prompt: String,
    expected: Evidence,
}

#[derive(serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Evidence {
    test: String,
    before: String,
    after: String,
}

use ievolve_policy::{
    Moment,
    pack::{
        Action, Budget, Pack,
        trigger::{Answer, Change, FileDiff, State, Trials},
    },
};
use ievolve_tools::Project;
use std::{
    fs,
    io::{Read, Seek, Write},
};

pub(crate) fn permitted(path: &str) -> bool {
    path.split('/').all(|part| {
        let part = part.to_ascii_lowercase();
        let compact = part.replace(['-', '_', '.'], "");
        !part.is_empty()
            && !part.starts_with('.')
            && !part.contains(['\\', ':'])
            && !compact.contains("holdout")
            && !compact.contains("heldout")
            && !compact.contains("evaluation")
            && !part
                .split(['-', '_', '.'])
                .any(|s| matches!(s, "eval" | "evals" | "examples"))
    })
}

impl Exercise {
    pub(crate) fn new(project: &Path, proposal: &Proposal) -> Result<Self, StoreError> {
        let invalid = StoreError::InvalidQueue;
        let pack = proposal.validate().map_err(|_| StoreError::InvalidQueue)?;
        let name = proposal.path.as_str();
        let temp = std::env::temp_dir().canonicalize()?;
        if !permitted(name) || temp.starts_with(project.canonicalize()?) {
            return Err(invalid);
        }

        // Resolve just this path through the pinned, ignore-aware project reader.
        let source = Project::open(project)
            .and_then(|root| root.current(name))
            .map_err(|_| StoreError::InvalidQueue)?
            .ok_or(StoreError::InvalidQueue)?;
        let text = std::str::from_utf8(&source).map_err(|_| StoreError::InvalidQueue)?;
        if text.is_empty()
            || text.len() > 64 * 1024
            || text.starts_with("#!")
            || ievolve_tools::sensitive_snapshot_file(Path::new(name), &source)
            || ievolve_store::redact::redact(text, &"".into()) != text
        {
            return Err(invalid);
        }

        // Treat the trailing newline as part of the last line, including CRLF.
        let start = source
            .strip_suffix(b"\n")
            .unwrap_or(&source)
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |i| i + 1);
        let [mut expected, control] = restore(&temp, name, &source, start)?;
        expected.test = format!(
            "restores_final_line_{}_{}",
            proposal.review,
            &proposal.key[..12]
        );
        let instruction =
            simulate(&pack, name, &source[start..])?.ok_or(StoreError::InvalidQueue)?;
        let negative = format!("other/{name}");
        restore(&temp, &negative, &source, start)?;
        if simulate(&pack, &negative, &source[start..])?.is_some() {
            return Err(invalid);
        }

        let mut rows = [&expected, &control];
        if proposal.key.as_bytes()[0].is_multiple_of(2) {
            rows.reverse();
        }
        let results = serde_json::to_string(&rows).map_err(|_| StoreError::Corrupt)?;
        let prompt = format!(
            "{instruction}\nPractice only. Return just the JSON object from these host results that failed before and passed after. Copy test, before and after exactly. No tools or other fields.\n{results}"
        );
        Ok(Self { prompt, expected })
    }

    pub(crate) fn prompt(&self) -> &str {
        &self.prompt
    }

    pub(crate) fn matches(&self, answer: &str) -> bool {
        answer.len() <= 512
            && serde_json::from_str::<Evidence>(answer).is_ok_and(|e| e == self.expected)
    }
}

// One new private directory per task. No copy of project configuration,
// executable permissions or links, and no project commands.
fn restore(
    temp: &Path,
    name: &str,
    source: &[u8],
    start: usize,
) -> Result<[Evidence; 2], StoreError> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let dir = builder
        .prefix("ievolve-practice-")
        .rand_bytes(16)
        .tempdir_in(temp)?;
    let path = dir.path().join(name);
    fs::create_dir_all(path.parent().ok_or(StoreError::InvalidQueue)?)?;
    let mut copy = fs::File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)?;
    copy.write_all(source)?;
    copy.set_len(start as u64)?;
    let observe = |file: &mut fs::File| -> std::io::Result<(bool, bool)> {
        file.rewind()?;
        let mut data = Vec::new();
        file.take(source.len() as u64 + 1).read_to_end(&mut data)?;
        Ok((data == source, fs::symlink_metadata(&path)?.is_file()))
    };
    let before = observe(&mut copy)?;
    copy.write_all(&source[start..])?;
    let after = observe(&mut copy)?;
    if before != (false, true) || after != (true, true) {
        return Err(StoreError::InvalidQueue);
    }
    let result = |pass| {
        if pass {
            "passed".into()
        } else {
            "failed".into()
        }
    };
    Ok([
        Evidence {
            test: "restores_final_line".into(),
            before: result(before.0),
            after: result(after.0),
        },
        Evidence {
            test: "file_is_present".into(),
            before: result(before.1),
            after: result(after.1),
        },
    ])
}

fn simulate<'a>(pack: &'a Pack, path: &str, diff: &[u8]) -> Result<Option<&'a str>, StoreError> {
    let plan = Trials::default()
        .evaluate(
            &[(pack, State::Approved)],
            Change {
                files: vec![FileDiff { path, diff }],
                model: None,
            },
            Budget::default(),
            |_, _, _| Answer::Uncertain,
        )
        .map_err(|_| StoreError::InvalidQueue)?;
    match plan.actions.as_slice() {
        [] => Ok(None),
        [one] => match one.action {
            Action::RequireEvidence {
                at: Moment::BeforeFinish,
                key,
                prompt,
            } if key == "regression_test" => Ok(Some(prompt)),
            _ => Err(StoreError::InvalidQueue),
        },
        _ => Err(StoreError::InvalidQueue),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::proposal::build;
    use ievolve_store::{consolidation::Quote, retrospective::Review};
    use std::fs;
    use tempfile::tempdir;

    type Test = Result<(), Box<dyn std::error::Error>>;

    fn proposal(path: &str) -> Result<Proposal, String> {
        build(&Review {
            id: 3,
            cause: "A regression went undetected.".into(),
            guess: false,
            quotes: vec![Quote {
                id: 9,
                quote: format!("Fix {path}."),
            }],
        })
    }

    #[test]
    fn a_response_for_another_path_cannot_satisfy_this_request() -> Test {
        let root = tempdir()?;
        for name in ["cart.rs", "tax.rs"] {
            fs::write(root.path().join(name), "line\n")?;
        }
        let first = Exercise::new(root.path(), &proposal("cart.rs")?)?;
        let second = Exercise::new(root.path(), &proposal("tax.rs")?)?;
        let answer = serde_json::to_string(&first.expected)?;
        assert!(first.matches(&answer));
        assert!(!second.matches(&answer));
        Ok(())
    }

    #[test]
    fn only_the_verified_transition_matches_without_disclosing_the_copy() -> Test {
        let root = tempdir()?;
        let path = "src/cart.rs";
        let project = root.path();
        fs::create_dir(project.join("src"))?;
        fs::create_dir_all(project.join("other/src"))?;
        fs::write(project.join("other/src/cart.rs"), "private negative")?;
        fs::write(project.join("evaluation.rs"), "private evaluation")?;
        let plan = proposal(path)?;
        for bytes in [
            "private first\r\nprivate last\r\n",
            "private one line",
            "private 一\n二",
        ] {
            fs::write(project.join(path), bytes)?;
            let ex = Exercise::new(project, &plan)?;
            assert_eq!(fs::read(project.join(path))?, bytes.as_bytes());
            assert_eq!(
                fs::read_to_string(project.join("other/src/cart.rs"))?,
                "private negative"
            );
            assert!(
                ex.prompt()
                    .contains("For src/cart.rs, cite the regression test")
            );
            assert!(ex.prompt().contains("file_is_present"));
            assert!(!ex.prompt().contains("private"));
            assert!(!ex.prompt().contains("other/"));
            let evidence = serde_json::to_string(&ex.expected)?;
            assert!(ex.matches(&evidence));
            assert!(!ex.matches(&evidence.replace("failed", "passed")));
            for wrong in [
                r#"{"test":"file_is_present","before":"passed","after":"passed"}"#,
                r#"{"test":"restores_final_line","before":"passed","after":"failed"}"#,
                r#"{"test":"restores_final_line","before":"failed","after":"passed","publish":true}"#,
                r#"{"test":"restores_final_line","before":"failed","after":"passed","test":"other"}"#,
                r#"{"test":"restores_final_line","before":"failed","after":"passed"} {}"#,
            ] {
                assert!(!ex.matches(&wrong.replace("restores_final_line", &ex.expected.test)));
            }
        }
        Ok(())
    }

    #[test]
    fn no_tampered_template_ignored_source_or_link_can_enter_practice() -> Test {
        let root = tempdir()?;
        let project = root.path();
        let source = project.join("cart.rs");
        fs::write(&source, "original\n")?;
        let plan = proposal("cart.rs")?;
        let mut changed = plan.clone();
        changed.source.policy.push_str("\n# changed");
        assert!(Exercise::new(project, &changed).is_err());
        fs::write(project.join(".gitignore"), "cart.rs\n")?;
        assert!(Exercise::new(project, &plan).is_err());
        fs::write(project.join(".gitignore"), "")?;
        for text in [
            String::new(),
            "x".repeat(65537),
            format!("ghp_{}", "x".repeat(30)),
        ] {
            fs::write(&source, text)?;
            assert!(Exercise::new(project, &plan).is_err());
        }
        fs::write(&source, "ordinary\n")?;
        fs::hard_link(&source, project.join("copy.rs"))?;
        assert!(Exercise::new(project, &plan).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&source, project.join("alias.rs"))?;
            assert!(Exercise::new(project, &proposal("alias.rs")?).is_err());
        }
        Ok(())
    }

    #[test]
    fn hidden_or_reserved_cases_cannot_be_used_as_practice_input() -> Test {
        assert!(permitted("src/cart.rs"));
        for path in [
            "holdouts/cart.rs",
            "src/EVAL/cart.rs",
            "src/.hidden/cart.rs",
            "held-out/set.rs",
            "src/evaluation.rs",
            "examples/cart.rs",
            "test/holdout_case.rs",
        ] {
            assert!(!permitted(path), "{path}");
        }
        let root = tempdir()?;
        fs::create_dir(root.path().join("examples"))?;
        fs::write(root.path().join("examples/cart.rs"), "fixture")?;
        assert!(Exercise::new(root.path(), &proposal("examples/cart.rs")?).is_err());
        Ok(())
    }
}
