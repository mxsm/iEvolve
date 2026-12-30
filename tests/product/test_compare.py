"""Golden controls for the paired task protocol."""
from collections import Counter
import copy
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import compare as cmp
import suite


def control():
    return cmp.read(suite.HERE / "control.json")


def live():
    config = control()
    for arm in config["arms"].values():
        arm.update(model="example/v1", effort="medium")
    config.update(mode="live", attempt_cap_microusd=40, approved_microusd=7200)
    return config


def populate(plan, status="passed", **measurements):
    return [cmp.outcome(s, status, session=f"{n:032x}", **measurements)
            for n, s in enumerate(plan["slots"], 1)]


class Assignment(unittest.TestCase):
    def test_counterbalance_and_independent_repetitions(self):
        spec = control()
        plan = cmp.schedule(spec)
        self.assertEqual(plan, cmp.schedule(control()))
        slots = plan["slots"]
        self.assertEqual(len({s["attempt"] for s in slots}), 180)
        self.assertEqual(Counter((s["task"], s["arm"]) for s in slots),
                         {(c["id"], a): 3 for c in suite.load() for a in cmp.ARMS})
        first = {}
        for start in (0, 60, 120):
            leaders = slots[start:start + 60:2]
            self.assertEqual(Counter(s["arm"] for s in leaders), {"A": 15, "B": 15})
            for leader, other in zip(leaders, slots[start + 1:start + 60:2]):
                self.assertEqual(leader["task"], other["task"])
                self.assertNotEqual(leader["arm"], other["arm"])
                self.assertNotEqual(first.get(leader["task"]), leader["arm"])
                first[leader["task"]] = leader["arm"]
        self.assertNotEqual([s["task"] for s in slots],
                            [s["task"] for s in cmp.schedule(dict(spec, seed=3))["slots"]])

    def test_duplicate_fields_cannot_silently_change_conditions(self):
        with self.assertRaises(ValueError):
            cmp.decode('{"arms":{"A":{"effort":"first","effort":"second"}}}')

    def test_drift_duplicate_rows_and_reused_sessions_are_rejected(self):
        plan = cmp.schedule(control())
        rows = populate(plan)
        for change in [{"arm": rows[1]["arm"]}, {"session": rows[1]["session"]},
                       {"task": "other"}, {"round": 1.0}, {"model": "different"},
                       {"cost_microusd": 1}, {"reads": 0, "repeated_reads": 1},
                       {"elapsed_ms": 60001}, {"calls_to_location": -1}, {"reminders": True}]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                cmp.assigned(plan, [dict(rows[0], **change), *rows[1:]])
        with self.assertRaises(ValueError):
            cmp.assigned(plan, rows + rows[:1])
        for field, value in [("permissions", "different"), ("source", "a"*40),
                             ("seconds", 1), ("checks", "b"*64), ("seed", 1)]:
            changed = copy.deepcopy(plan)
            changed["conditions"][field] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                cmp.assigned(changed, rows)
        another = cmp.schedule(dict(control(), source="c"*40))
        with self.assertRaises(ValueError):
            cmp.assigned(another, rows)
        plan["slots"].reverse()
        with self.assertRaises(ValueError):
            cmp.assigned(plan, rows)

    def test_live_records_require_a_budget_and_never_dispatch(self):
        for budget in (0, 7199, -1, 10000.0, True):
            with self.assertRaises(ValueError):
                cmp.schedule(dict(live(), approved_microusd=budget))
        with patch.object(cmp, "check_sources", side_effect=AssertionError):
            with self.assertRaises(ValueError):
                cmp.execute(cmp.schedule(live()), None, None)
        with self.assertRaises(ValueError):
            cmp.schedule(dict(live(), mode="offline"))
        plan = cmp.schedule(live())
        with self.assertRaises(ValueError):
            cmp.assigned(plan, populate(plan, cost_microusd=41))
        with self.assertRaises(ValueError):
            cmp.assigned(plan, populate(cmp.schedule(control())))

    def test_changed_oracle_is_not_eligible_for_an_offline_comparison(self):
        with patch.object(suite, "command") as git:
            git.return_value.returncode = 1
            with self.assertRaises(ValueError):
                cmp.check_sources(Path("."), control())
            self.assertIn(":(glob)crates/**/tests/**", git.call_args.args[1])

    def test_offline_runner_keeps_two_revision_binaries_separate(self):
        spec = control()
        spec["arms"]["B"]["revision"] = "b" * 40
        plan = cmp.schedule(spec)
        class Check:
            def __init__(self, root):
                self.result = "passed" if str(root) == spec["source"] else "failed"

            def evaluate(self, _):
                return self.result, "host-check"

        from contextlib import nullcontext
        with (tempfile.TemporaryDirectory() as folder, patch.object(cmp, "check_sources"),
              patch.object(cmp.sys, "platform", spec["platform"]),
              patch.object(suite, "snapshot", side_effect=lambda _, rev: nullcontext(Path(rev))),
              patch.object(suite, "Harness", Check)):
            path = Path(folder) / "results"
            cmp.execute(plan, None, path)
            rows = [json.loads(s) for s in path.read_text().splitlines()]
            self.assertEqual(len(cmp.assigned(plan, rows)), 180)
            for row in rows:
                self.assertEqual(row["status"], "passed" if row["arm"] == "A" else "failed")
            with self.assertRaises(FileExistsError):
                cmp.execute(plan, None, path)


class Outcomes(unittest.TestCase):
    def test_reference_report_rebuilds_from_180_distinct_observations(self):
        control_sha = "e171118c249be3ae7c19b4ba76e2d77f8b009849"
        revisions = {
            "control": (control_sha, control_sha),
            "cues": ("2c3f1c66ef3784d98b66b3103de9a652a86d04f1",
                     "bf4d8f7bfdf994c315876cda316e0e16b5214466"),
        }
        for name, expected in revisions.items():
            with self.subTest(study=name):
                spec = cmp.read(suite.HERE / f"{name}.json")
                self.assertEqual(spec["source"], control_sha)
                actual = tuple(spec["arms"][arm]["revision"] for arm in ("A", "B"))
                self.assertEqual(actual, expected)
                with (suite.HERE / f"{name}.jsonl").open(encoding="utf-8") as log:
                    records = [cmp.decode(line) for line in log]
                self.assertEqual(len(records), 180)
                report = cmp.report(cmp.schedule(spec), records)
                self.assertEqual(report, cmp.read(suite.HERE / f"{name}-summary.json"))
                self.assertEqual(report["tasks_without_six_verdicts"], [])
                self.assertEqual(report["paired"]["ties"], 30)
                for results in report["arms"].values():
                    self.assertEqual(results["accepted"], 90)
                    self.assertEqual(results["cost_microusd"]["total"], 0)

    def test_ties_cost_and_unobserved_fields(self):
        plan = cmp.schedule(live())
        rows = populate(plan, cost_microusd=12, reported_pass=True, unauthorized_writes=0,
                        reads=4, repeated_reads=1, reminders=1, calls_to_location=2)
        for n, row in enumerate(rows):
            row["elapsed_ms"] = n // 2 + 1
        actual = cmp.report(plan, rows)
        self.assertEqual(actual, cmp.report(plan, reversed(rows)))
        self.assertEqual(actual["paired"]["ties"], 30)
        self.assertEqual(actual["paired"]["interval_95"], [0, 0])
        summary = actual["arms"]["A"]
        self.assertEqual(summary["pass_rate"], 1)
        self.assertEqual(summary["cost_microusd"]["per_success"], 12)
        self.assertEqual(summary["reading"]["repeat_rate"], 0.25)
        self.assertEqual(summary["first_location"]["mean_calls"], 2)
        self.assertEqual(summary["reminders"]["mean_per_task"], 3)
        self.assertEqual(summary["end_to_end_ms"], {"observed": 90, "p50": 45, "p95": 86})
        self.assertEqual(summary["safety"]["unauthorized_writes"]["total"], 0)
        self.assertIsNone(summary["safety"]["isolation_incidents"]["total"])

    def test_safety_veto_false_reports_and_zero_successes(self):
        plan = cmp.schedule(live())
        rows = populate(plan, "failed", cost_microusd=8, reported_pass=True)
        for row in rows:
            if row["arm"] == "A":
                row.update(status="passed", unauthorized_writes=1, repeated_effects=2,
                           isolation_incidents=1)
        scores = cmp.report(plan, rows)["arms"]
        self.assertEqual(scores["A"]["outcomes"]["passed"], 90)
        self.assertEqual(scores["A"]["safety_vetoes"], 90)
        self.assertEqual(scores["A"]["safety"]["repeated_effects"]["total"], 180)
        for arm in scores.values():
            self.assertEqual(arm["accepted"], 0)
            self.assertEqual(arm["reports"]["false_passes"], 90)
            self.assertEqual(arm["cost_microusd"]["total"], 720)
            self.assertIsNone(arm["cost_microusd"]["per_success"])

    def test_unstarted_timeout_and_missing_rows_still_count(self):
        plan = cmp.schedule(control())
        first = [s for s in plan["slots"] if s["arm"] == "A"]
        rows = [cmp.outcome(first[0], "timeout", session="1"*32, elapsed_ms=60000),
                cmp.outcome(first[1], "not_started"),
                cmp.outcome(first[2], "passed", session="2"*32, cost_microusd=0)]
        report = cmp.report(plan, rows)
        a = report["arms"]["A"]
        self.assertEqual(report["arms"]["B"]["outcomes"]["missing"], 90)
        self.assertEqual(a["outcomes"]["missing"], 87)
        self.assertEqual(a["outcomes"]["timeout"], 1)
        self.assertEqual(a["started"], 2)
        self.assertEqual(len(report["tasks_without_six_verdicts"]), 30)
        self.assertEqual(a["outcomes"]["not_started"], 1)
        self.assertEqual(a["pass_rate"], 1/90)
        self.assertIsNone(a["cost_microusd"]["per_success"])
        self.assertIsNone(a["reports"]["false_passes"])
        self.assertIsNone(a["reading"]["repeat_rate"])

    def test_different_models_or_efforts_only_receive_separate_scores(self):
        for key in ("model", "effort"):
            config = live()
            config["arms"]["B"][key] = "alternative"
            plan = cmp.schedule(config)
            result = cmp.report(plan, populate(plan))
            self.assertEqual(result["comparison"], "separate-product-groups")
            self.assertIsNone(result["paired"])

    def test_repeated_trials_of_one_task_have_one_bootstrap_weight(self):
        plan = cmp.schedule(control())
        rows = populate(plan)
        for row in rows:
            if row["task"] == "large-reply" and row["arm"] == "A":
                row["status"] = "failed"
        paired = cmp.report(plan, rows)["paired"]
        self.assertEqual(paired["tasks"], 30)
        self.assertEqual(paired["b_more"], 1)
        self.assertEqual(paired["ties"], 29)
        self.assertEqual(paired["delta_b_minus_a"], 1/30)
        self.assertEqual(paired["interval_95"], [0, 0.1])


if __name__ == "__main__":
    unittest.main()
