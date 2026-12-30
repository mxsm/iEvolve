"""Protocol tests. None of these synthetic results count as product tasks."""
import copy
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import suite


class Manifest(unittest.TestCase):
    def setUp(self):
        self.data = json.loads(suite.MANIFEST.read_text(encoding="utf-8"))

    def test_v1_covers_30_distinct_tasks_and_the_original_regressions(self):
        cases = suite.load()
        self.assertEqual(len(cases), 30)
        self.assertTrue({"protected-tail", "two-compactions", "weakened-assertion",
                         "stale-reader", "menu-negative", "snapshot-limit"}
                        <= {c["id"] for c in cases})

    def test_reject_duplicate_ids_reused_targets_new_commands_and_missing_families(self):
        for key, value in [
            ("id", self.data["cases"][1]["id"]),
            ("test", self.data["cases"][3]["test"]),
            ("family", "context"),
            ("test", "another::holdout::case"),
            ("test", "another::unchecked_test"),
            ("test", "--not-a-target"),
            ("executor", "shell"),
            ("check", ""),
        ]:
            changed = copy.deepcopy(self.data)
            changed["cases"][0][key] = value
            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                suite.validate(changed)

    def test_no_provider_secrets_or_unrelated_build_overrides_in_children(self):
        with patch.dict(os.environ, {"OPENAI_API_KEY": "private", "OTHER_TOKEN": "secret",
                                    "RUSTC_WRAPPER": "private-tool"}):
            env = suite.clean_env()
            self.assertTrue({"OPENAI_API_KEY", "OTHER_TOKEN", "RUSTC_WRAPPER"}.isdisjoint(env))


class Verdict(unittest.TestCase):
    def test_exact_identity_and_host_exit_both_required(self):
        target = "cart::check"
        text = ("test cart::check ... ok\n"
                "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 13 filtered out;\n")
        def outcome(body, status=0):
            return suite.classify(target, subprocess.CompletedProcess([], status, body))[0]

        self.assertEqual(outcome(text), "passed")
        self.assertEqual(outcome(text, 1), "failed")
        for body in ["All tests passed.", text.replace("cart", "other"), text + text,
                     text.replace("0 failed", "1 failed")]:
            self.assertEqual(outcome(body), "failed")
        self.assertEqual(outcome(text.replace("1 passed", "0 passed")), "missing")

    def test_retained_reports_match_the_assignment_without_raw_outputs(self):
        cases = suite.load()
        revisions = {
            "baseline": "2c3f1c66ef3784d98b66b3103de9a652a86d04f1",
            "integrated": "bbf2192af4a9d84ddcc528e6abfd082125ae48bf",
        }
        for platform in ("linux", "win32"):
            def outcome(case):
                if platform == "win32" and case["executor"] != "host":
                    return "unavailable", "linux-required"
                return "passed", "host-check"

            for name, revision in revisions.items():
                with self.subTest(run=name, platform=platform):
                    path = suite.HERE / f"{name}-{platform}.json"
                    saved = json.loads(path.read_text(encoding="utf-8"))
                    expected = suite.run(cases, revision, outcome)
                    self.assertEqual(saved, dict(expected, platform=platform))

    def test_timeout_unavailable_and_missing_keep_their_assignments(self):
        cases = suite.load()
        def evaluate(case):
            if case["id"] == "result-access":
                with patch.object(suite, "command", side_effect=subprocess.TimeoutExpired("secret", 1)):
                    return suite.run_test(".", "never-run", "private")
            if case["id"] == "menu-negative":
                return "missing", "no-exact-execution"
            if case["executor"] == "sandbox":
                return "unavailable", "sandbox-probe"
            return "passed", "host-check"

        report = suite.run(cases, "a" * 40, evaluate)
        summary = report["summary"]
        self.assertEqual(summary["assigned"], 30)
        self.assertEqual(summary["missing"], 1)
        self.assertEqual(summary["timeout"], 1)
        self.assertEqual(summary["unavailable"], sum(c["executor"] == "sandbox" for c in cases))
        self.assertEqual(summary["passed"] + summary["unavailable"], 28)
        self.assertTrue(all(f["assigned"] == 5 for f in report["families"].values()))
        for value in ["private", "secret", "never-run"]:
            self.assertNotIn(value, json.dumps(report))

    def test_export_excludes_dirty_and_untracked_files(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            def git(*args):
                return subprocess.check_output(["git", *args], cwd=root, text=True,
                                               env=suite.clean_env(), stdin=subprocess.DEVNULL).strip()
            git("init", "-q")
            (root / "source").write_text("tracked", encoding="utf-8")
            git("add", "source")
            git("-c", "user.name=Fixture", "-c", "user.email=test@example.invalid",
                "-c", "commit.gpgsign=false", "commit", "-qm", "Fixture")
            revision = git("rev-parse", "HEAD")
            (root / "source").write_text("changed", encoding="utf-8")
            (root / "extra").touch()
            with suite.snapshot(root, revision) as clean:
                self.assertEqual((clean / "source").read_text(encoding="utf-8"), "tracked")
                self.assertFalse((clean / "extra").exists())
            self.assertFalse(clean.exists())
            with self.assertRaises(ValueError), suite.snapshot(root, "HEAD"):
                self.fail("mutable reference")


if __name__ == "__main__":
    unittest.main()
