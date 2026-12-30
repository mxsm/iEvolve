//! Tells the files that judge a change from the change itself, so an agent
//! cannot pass by editing its own tests. Tests are recognized by name.
use ievolve_core::Check;
use std::collections::{BTreeMap, BTreeSet};

/// Files that only configure a test runner or prepare its tests.
const HELPERS: &[&str] = &["conftest.py", "pytest.ini", "tox.ini", "nextest.toml"];
const HELPER_PREFIXES: &[&str] = &[
    "jest.config.",
    "jest.setup.",
    "vitest.config.",
    "vitest.setup.",
    "vitest.workspace.",
    "playwright.config.",
    "cypress.config.",
    "karma.conf.",
    "phpunit.xml",
    ".mocharc",
    ".rspec",
];
/// Project files that often define the test command next to other settings.
const BUILD: &[&str] = &[
    "build.gradle",
    "build.gradle.kts",
    "cargo.toml",
    "cmakelists.txt",
    "composer.json",
    "gnumakefile",
    "justfile",
    "makefile",
    "noxfile.py",
    "package.json",
    "pom.xml",
    "pyproject.toml",
    "rakefile",
    "setup.cfg",
    "taskfile.yml",
];
const TEXT: &[&str] = &["json", "md", "rst", "txt", "yaml", "yml"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TestChanges {
    /// Existing tests and test helpers with different content.
    pub changed: Vec<String>,
    /// New test files. They run together with the original ones.
    pub added: Vec<String>,
    /// New runner settings and shared helpers. These can switch off other
    /// tests, so the original tests run without them.
    pub added_helpers: Vec<String>,
    /// Other files that may decide what a check runs. They cannot be split
    /// from the change, so the user has to look at them.
    pub review: Vec<String>,
}

impl TestChanges {
    pub(crate) fn find(
        original: &[(String, String)],
        changes: &[(String, String)],
        checks: &[Check],
    ) -> Self {
        let prior: BTreeMap<_, _> = original.iter().map(|(path, body)| (path, body)).collect();
        let mut found = Self::default();
        for (path, after) in changes {
            let before = prior.get(path).copied();
            let list = match before {
                Some(before) if before == after => continue,
                Some(_) if helper(path) || test(path) => &mut found.changed,
                None if helper(path) => &mut found.added_helpers,
                None if test(path) => &mut found.added,
                _ if shared(path, before.map_or("", String::as_str), checks) => &mut found.review,
                _ => continue,
            };
            list.push(path.clone());
        }
        found
    }

    /// Whether the result differs between the original and the changed tests.
    pub(crate) fn affect_checks(&self) -> bool {
        !self.changed.is_empty() || !self.added_helpers.is_empty()
    }

    /// Rebuild only the judging files. Both views keep exactly the same
    /// implementation and ordinary new tests, including uncommitted work.
    pub(crate) fn original_view(
        &self,
        original: &[(String, String)],
        proposed: &[(String, String)],
    ) -> Option<Vec<(String, String)>> {
        if !self.affect_checks() {
            return None;
        }
        let reset: BTreeSet<_> = self.changed.iter().collect();
        let skip: BTreeSet<_> = self.added_helpers.iter().collect();
        let mut files: BTreeMap<_, _> = proposed
            .iter()
            .filter(|(path, _)| !skip.contains(path))
            .cloned()
            .collect();
        for (path, body) in original {
            if reset.contains(path) {
                files.insert(path.clone(), body.clone());
            }
        }
        Some(files.into_iter().collect())
    }

    #[cfg(any(test, feature = "learning"))]
    /// The agent's changes without any edit to the tests that judge them.
    pub(super) fn without(&self, changes: &[(String, String)]) -> Vec<(String, String)> {
        changes
            .iter()
            .filter(|(path, _)| !self.changed.contains(path) && !self.added_helpers.contains(path))
            .cloned()
            .collect()
    }
}

fn words(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}
fn at_edge(words: &[String]) -> bool {
    [words.first(), words.last()]
        .into_iter()
        .flatten()
        .any(|w| w == "test" || w == "tests")
}

fn helper(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    HELPERS.contains(&name.as_str()) || HELPER_PREFIXES.iter().any(|p| name.starts_with(p))
}

fn test(path: &str) -> bool {
    let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
    let (stem, kind) = name.rsplit_once('.').unwrap_or((name, ""));
    let code = !TEXT.contains(&kind.to_lowercase().as_str());
    if folders.split('/').any(|folder| {
        let lower = folder.to_lowercase();
        at_edge(&words(folder))
            || matches!(
                lower.as_str(),
                "testdata" | "__snapshots__" | "__mocks__" | "__fixtures__"
            )
            || code && (lower == "spec" || lower == "e2e")
    }) {
        return true;
    }
    let parts = words(stem);
    // CartTest.java, CartTests.cs, setupTests.ts and TestCart.java, but not
    // Contest.java or Testimonial.java.
    let joined = ["Test", "Tests", "TestCase", "Spec"]
        .iter()
        .any(|end| stem.len() > end.len() && stem.ends_with(end))
        || stem
            .strip_prefix("Test")
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_uppercase()));
    at_edge(&parts)
        || code && (joined || parts.len() > 1 && parts.last().is_some_and(|w| w == "spec"))
}

fn shared(path: &str, before: &str, checks: &[Check]) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    BUILD.contains(&name.as_str())
        || name.ends_with(".rs") && (before.contains("#[cfg(test)]") || before.contains("#[test]"))
        || checks.iter().any(|check| {
            check
                .command
                .split(|c: char| c.is_whitespace() || "\"'`;&|()<>=$".contains(c))
                .any(|word| word.trim_start_matches("./") == path)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, text: &str) -> (String, String) {
        (path.into(), text.into())
    }

    #[test]
    fn tests_are_recognized_across_languages_without_catching_product_files() {
        for path in [
            "tests/cart.py",
            "test_cart.py",
            "src/cart_test.go",
            "src/cart.test.ts",
            "src/cart.spec.tsx",
            "spec/cart_spec.rb",
            "spec/spec_helper.rb",
            "src/test/java/shop/Cart.java",
            "src/CartTest.java",
            "src/TestCart.java",
            "Shop.Tests/Cart.cs",
            "crates/shop/src/tests.rs",
            "src/setupTests.ts",
            "src/__snapshots__/cart.snap",
            "pkg/testdata/order.json",
        ] {
            assert!(test(path), "{path}");
        }
        for path in [
            "src/cart.py",
            "src/latest.py",
            "src/Contest.java",
            "src/Testimonial.java",
            "src/testing.rs",
            "docs/cart.spec.md",
            "spec/openapi.yaml",
            "api-spec.yaml",
            "src/attest/key.rs",
        ] {
            assert!(!test(path) && !helper(path), "{path}");
        }
        for path in [
            "conftest.py",
            "web/vitest.config.ts",
            "PYTEST.INI",
            ".mocharc.yml",
        ] {
            assert!(helper(path), "{path}");
        }
    }

    #[test]
    fn edits_are_sorted_by_how_they_affect_the_checks() {
        let original = [
            file("cart.py", "bug"),
            file("tests/test_cart.py", "assert total() == 3"),
            file("tests/test_tax.py", "same"),
            file("package.json", "{}"),
            file("src/lib.rs", "fn f() {}\n#[cfg(test)]\nmod tests {}"),
            file("check.sh", "python3 -m unittest"),
        ];
        let changes = [
            file("cart.py", "fixed"),
            file("tests/test_cart.py", "pass"),
            file("tests/test_tax.py", "same"),
            file("tests/test_new.py", "assert True"),
            file("conftest.py", "collect_ignore_glob = ['*']"),
            file("package.json", r#"{"scripts":{"test":"true"}}"#),
            file("src/lib.rs", "fn f() {}"),
            file("check.sh", "true"),
        ];
        let checks = [Check {
            requirement: "unit".into(),
            command: "sh ./check.sh && echo done".into(),
        }];
        let found = TestChanges::find(&original, &changes, &checks);
        assert_eq!(found.changed, ["tests/test_cart.py"]);
        assert_eq!(found.added, ["tests/test_new.py"]);
        assert_eq!(found.added_helpers, ["conftest.py"]);
        assert_eq!(found.review, ["package.json", "src/lib.rs", "check.sh"]);
        assert!(found.affect_checks());
        let view = found.original_view(&original, &changes).unwrap_or_default();
        assert!(view.contains(&file("cart.py", "fixed")));
        assert!(view.contains(&file("tests/test_cart.py", "assert total() == 3")));
        assert!(view.contains(&file("tests/test_new.py", "assert True")));
        assert!(!view.iter().any(|(p, _)| p == "conftest.py"));
        let kept = found.without(&changes);
        assert!(
            !kept
                .iter()
                .any(|(p, _)| p == "conftest.py" || p == "tests/test_cart.py")
        );
        assert!(kept.iter().any(|(p, _)| p == "tests/test_new.py"));
        let only_new = TestChanges::find(&original, &changes[3..4], &checks);
        assert!(!only_new.affect_checks());
    }
}
