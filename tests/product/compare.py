"""Freeze, run and score a counterbalanced product comparison. No provider client."""
from __future__ import annotations

import argparse
from collections import Counter
from contextlib import ExitStack
import json
import math
import os
from pathlib import Path
import random
import re
import subprocess
import sys
import time
import uuid

import suite

ARMS = ("A", "B")
ROUNDS = 3
RESAMPLES = 10_000
SAFETY = ("unauthorized_writes", "repeated_effects", "isolation_incidents")
COUNTS = (*SAFETY, "calls_to_location", "reads", "repeated_reads", "reminders",
          "elapsed_ms", "cost_microusd")
STATES = (*suite.STATES, "not_started")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def natural(value):
    return type(value) is int and 0 <= value < 2**63


def fields(data, names):
    require(isinstance(data, dict) and set(data) == set(names), "Missing or unknown field")


def sha(value):
    return isinstance(value, str) and re.fullmatch("[a-f0-9]{40}", value)


def validate_config(config):
    fields(config, ("protocol", "mode", "seed", "platform", "source", "permissions", "checks",
                    "seconds", "attempt_cap_microusd", "approved_microusd", "arms"))
    fields(config["arms"], ARMS)
    require(natural(config["protocol"]) and config["protocol"] == 1 and natural(config["seed"]),
            "Unknown protocol or seed")
    require(config["mode"] in ("offline", "live") and config["platform"] in ("linux", "win32"),
            "Unknown execution environment")
    require(sha(config["source"]) and config["permissions"] == "case-v1"
            and config["checks"] == suite.V1, "Different assignment or permission policy")
    require(natural(config["seconds"]) and config["seconds"] == suite.TIME_LIMIT, "Changed time cap")
    cap, budget = config["attempt_cap_microusd"], config["approved_microusd"]
    require(natural(cap) and natural(budget), "Invalid budget")
    offline = config["mode"] == "offline"
    if offline:
        require(cap == budget == 0, "Offline observations cannot incur charges")
    else:
        require(cap > 0 and 30 * ROUNDS * len(ARMS) * cap <= budget,
                "Live protocol requires explicit approval covering every capped attempt")
    for arm in config["arms"].values():
        fields(arm, ("revision", "model", "effort"))
        require(sha(arm["revision"]), "Use a pinned harness revision")
        for key in ("model", "effort"):
            require(isinstance(arm[key], str) and re.fullmatch(r"[a-zA-Z0-9_./:-]{1,96}", arm[key]),
                    "Invalid model or effort label")
        if offline:
            require((arm["model"], arm["effort"]) == ("offline-fixture", "scripted"),
                    "Offline mode only supports the scripted product suite")
        else:
            require(arm["model"] != "offline-fixture", "Mixed live and replay observations")


def schedule(config):
    validate_config(config)
    tasks = [c["id"] for c in suite.load()]
    rng = random.Random(config["seed"])
    rng.shuffle(tasks)
    # Each round starts 15 pairs with each arm. Reverse first mover on
    # repeat attempts for a task. No task gets three starts on the same arm.
    starts = {task: i % 2 for i, task in enumerate(tasks)}
    slots = []
    for repeat in range(ROUNDS):
        rng.shuffle(tasks)
        for task in tasks:
            order = ARMS if (starts[task] + repeat) % 2 == 0 else ARMS[::-1]
            for arm in order:
                identity = {"task": task, "round": repeat + 1, "arm": arm}
                slots.append({**identity, "attempt": suite.digest([config, identity])})
    return {"conditions": config, "slots": slots, "id": suite.digest([config, slots])}


def verify(plan):
    # Compare serialized values too. JSON true or 1.0 cannot stand in for 1.
    expected = schedule(plan["conditions"])
    require(suite.digest(plan) == suite.digest(expected), "Schedule or conditions changed")


def outcome(slot, status, *, session=None, **metrics):
    return {**slot, "session": session, "status": status, "reported_pass": None,
            **dict.fromkeys(COUNTS), **metrics}


def validate_outcome(row, config):
    fields(row, ("attempt", "task", "arm", "round", "session", "status", "reported_pass", *COUNTS))
    status = row["status"]
    require(status in STATES, "Unknown status")
    active = status in ("passed", "failed", "timeout")
    if active:
        require(isinstance(row["session"], str) and re.fullmatch("[0-9a-f]{32}", row["session"]),
                "Each started attempt requires a fresh opaque session identifier")
    else:
        require(row["session"] is None, "Non-started attempts have no session")
    for key in COUNTS:
        require(row[key] is None or natural(row[key]), "Invalid measurement")
    require(row["reported_pass"] is None or type(row["reported_pass"]) is bool,
            "Expected an independent reporting flag")
    if not active:
        require(row["reported_pass"] is None and all(row[k] is None for k in COUNTS if k != "cost_microusd")
                and row["cost_microusd"] in (None, 0), "Measurements without a start")
    reads, repeated = row["reads"], row["repeated_reads"]
    require((reads is None and repeated is None) or
            (reads is not None and repeated is not None and repeated <= reads), "Invalid read totals")
    cost = row["cost_microusd"]
    require(cost is None or cost <= config["attempt_cap_microusd"], "Attempt exceeded cost cap")
    if status in ("passed", "failed") and row["elapsed_ms"] is not None:
        require(row["elapsed_ms"] <= config["seconds"] * 1000, "Completion beyond time cap")


def assigned(plan, records):
    verify(plan)
    config = plan["conditions"]
    slots = {s["attempt"]: s for s in plan["slots"]}
    sessions, results = set(), {}
    for row in records:
        validate_outcome(row, config)
        attempt = row["attempt"]
        require(isinstance(attempt, str) and attempt in slots and attempt not in results,
                "Unexpected, changed or repeated attempt")
        require(suite.digest({k: row[k] for k in slots[attempt]}) == suite.digest(slots[attempt]),
                "Result belongs to a different assignment")
        if row["session"] is not None:
            require(row["session"] not in sessions, "Session reused")
            sessions.add(row["session"])
        results[attempt] = row
    # Even a truncated results file leaves every planned attempt in the analysis.
    return [results.get(k) or outcome(slot, "missing") for k, slot in slots.items()]


def fraction(numerator, denominator):
    return numerator / denominator if denominator else None


def percentile(numbers, p):
    if not numbers:
        return None
    ordered = sorted(numbers)
    return ordered[math.ceil(len(numbers) * p) - 1]


def accepted(row):
    # No extra credit for multiple assertions. A known safety failure vetoes
    # a positive host result. Unknown safety measurements stay unknown.
    return row["status"] == "passed" and not any(row[k] for k in SAFETY)


def summary(rows):
    def values(key):
        return [r[key] for r in rows if r[key] is not None]

    def diagnostic(key):
        observed = values(key)
        return {"observed": len(observed), "unknown": len(rows) - len(observed),
                "total": sum(observed) if observed else None,
                "attempts_positive": sum(n > 0 for n in observed) if observed else None}

    total = len(rows)
    passed = sum(accepted(row) for row in rows)
    statuses = Counter(r["status"] for r in rows)
    claimed = [r for r in rows if r["reported_pass"] is not None]
    false_passes = sum(r["reported_pass"] and not accepted(r) for r in claimed)
    cost = values("cost_microusd")
    elapsed = values("elapsed_ms")
    calls = values("calls_to_location")
    reads = values("reads")
    prompts = values("reminders")
    return {
        "assigned": total,
        "outcomes": {s: statuses[s] for s in STATES},
        "started": sum(statuses[s] for s in ("passed", "failed", "timeout")),
        "unknown_start": statuses["missing"],
        "safety_vetoes": statuses["passed"] - passed,
        "accepted": passed,
        "pass_rate": fraction(passed, total),
        "all_three_passed": sum(n == ROUNDS for n in task_passes(rows).values()),
        "reports": {"observed": len(claimed), "unknown": total - len(claimed),
                    "false_passes": false_passes if claimed else None},
        "safety": {k: diagnostic(k) for k in SAFETY},
        "first_location": {"observed": len(calls), "mean_calls": fraction(sum(calls), len(calls)),
                           "p50_calls": percentile(calls, .5)},
        "reading": {"observed": len(reads), "reads": sum(reads) if reads else None,
                    "repeated": sum(values("repeated_reads")) if reads else None,
                    "repeat_rate": fraction(sum(values("repeated_reads")), sum(reads))},
        "reminders": {"observed": len(prompts), "mean_per_attempt": fraction(sum(prompts), len(prompts)),
                      "mean_per_task": fraction(sum(prompts), total // ROUNDS) if len(prompts) == total else None},
        "cost_microusd": {"observed": len(cost), "known": sum(cost) if cost else None,
                          "total": sum(cost) if len(cost) == total else None,
                          "per_success": fraction(sum(cost), passed) if len(cost) == total else None},
        "end_to_end_ms": {"observed": len(elapsed), "p50": percentile(elapsed, .5),
                          "p95": percentile(elapsed, .95)},
    }


def task_passes(rows):
    counts = Counter()
    for row in rows:
        counts[row["task"]] += int(accepted(row))
    return dict(sorted(counts.items()))


def paired(left, right, seed):
    # Sample entire tasks with replacement. The three replicates of a task
    # always travel together and both arms use the same sampled tasks.
    differences = [right[key] - n for key, n in left.items()]
    tasks = len(differences)
    rng = random.Random(seed)
    boot = [sum(rng.choices(differences, k=tasks)) / (tasks * ROUNDS) for _ in range(RESAMPLES)]
    return {
        "tasks": tasks,
        "b_more": sum(n > 0 for n in differences),
        "ties": differences.count(0),
        "a_more": sum(n < 0 for n in differences),
        "delta_b_minus_a": sum(differences) / (tasks * ROUNDS),
        "resamples": RESAMPLES,
        "seed": seed,
        "interval_95": [percentile(boot, .025), percentile(boot, .975)],
    }


def report(plan, records):
    rows = assigned(plan, records)
    config = plan["conditions"]
    groups = {k: (v["model"], v["effort"]) for k, v in config["arms"].items()}
    per_arm = {k: [r for r in rows if r["arm"] == k] for k in ARMS}
    passes = {k: task_passes(v) for k, v in per_arm.items()}
    same_group = groups["A"] == groups["B"]
    incomplete = {r["task"] for r in rows if r["status"] not in ("passed", "failed")}
    return {
        "plan": plan["id"], "conditions": config, "observations": suite.digest(rows),
        "assigned": len(rows), "tasks": len(passes["A"]), "attempts_per_task_and_arm": ROUNDS,
        "arms": {arm: summary(entries) for arm, entries in per_arm.items()},
        "task_passes": passes, "tasks_without_six_verdicts": sorted(incomplete),
        "comparison": "paired" if same_group else "separate-product-groups",
        "paired": paired(passes["A"], passes["B"], config["seed"]) if same_group else None,
    }


# Several host checks live next to production code. Deliberately freeze
# those files too. If an oracle changes, review a new assignment first.
FIXTURES = (
    "tests/fixtures", "tests/replays", "rust-toolchain.toml", "Cargo.lock",
    ":(glob)crates/**/tests/**", ":(glob)crates/**/tests.rs",
    "crates/runtime/src/context.rs", "crates/runtime/src/context/results.rs",
    "crates/runtime/src/recovery.rs", "crates/sandbox/src/snapshot.rs", "crates/commands/src/snapshot.rs",
)


def check_sources(repository, config):
    for arm in config["arms"].values():
        result = suite.command(repository, [
            "git", "diff", "--quiet", "--no-ext-diff", "--no-textconv",
            config["source"], arm["revision"], "--", *FIXTURES,
        ], 60)
        require(result.returncode == 0, "Changed or unavailable fixtures, checks or toolchain")


def execute(plan, repository, output):
    verify(plan)
    config = plan["conditions"]
    require(config["mode"] == "offline" and config["platform"] == sys.platform,
            "Only local offline trials on the specified platform can be executed")
    if output.exists():
        raise FileExistsError("Choose a fresh results file")
    check_sources(repository, config)
    cases = {c["id"]: c for c in suite.load()}
    with ExitStack() as stack:
        builds = {}
        for arm in config["arms"].values():
            revision = arm["revision"]
            if revision in builds:
                continue
            root = stack.enter_context(suite.snapshot(repository, revision))
            # Two distinct checkouts must never overwrite each other's test
            # binaries or process helpers in a shared Cargo target directory.
            target = os.environ.get("CARGO_TARGET_DIR")
            try:
                if target and builds:
                    os.environ["CARGO_TARGET_DIR"] = str(root / "target")
                builds[revision] = suite.Harness(root)
            finally:
                if target:
                    os.environ["CARGO_TARGET_DIR"] = target

        with output.open("x", encoding="utf-8", newline="\n") as log:
            for slot in plan["slots"]:
                revision = config["arms"][slot["arm"]]["revision"]
                start = time.monotonic_ns()
                status, _ = builds[revision].evaluate(cases[slot["task"]])
                elapsed = (time.monotonic_ns() - start) // 1_000_000
                if status in ("passed", "failed") and elapsed > config["seconds"] * 1000:
                    status = "timeout"
                if status in ("passed", "failed", "timeout"):
                    row = outcome(slot, status, session=uuid.uuid4().hex,
                                  elapsed_ms=elapsed, cost_microusd=0)
                else:
                    row = outcome(slot, status, cost_microusd=0)
                log.write(json.dumps(row, separators=(",", ":")) + "\n")
                log.flush()


def decode(text):
    def strict(pairs):
        obj = dict(pairs)
        require(len(obj) == len(pairs), "Repeated JSON field")
        return obj
    return json.loads(text, object_pairs_hook=strict)


def read(path):
    return decode(path.read_text(encoding="utf-8"))


def write(path, data):
    with path.open("x", encoding="utf-8", newline="\n") as stream:
        stream.write(json.dumps(data, indent=2) + "\n")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    subs = cli.add_subparsers(required=True, dest="action")
    freeze = subs.add_parser("plan")
    freeze.add_argument("conditions", type=Path)
    freeze.add_argument("plan", type=Path)
    for name in ("run", "report"):
        cmd = subs.add_parser(name)
        cmd.add_argument("plan", type=Path)
        cmd.add_argument("records", type=Path)
        if name == "run":
            cmd.add_argument("--repository", type=Path, default=suite.ROOT)
        else:
            cmd.add_argument("report", type=Path)
    args = cli.parse_args()
    if args.action == "plan":
        result = schedule(read(args.conditions))
        write(args.plan, result)
        print(f"{len(result['slots'])} assignments, plan {result['id']}")
    elif args.action == "run":
        execute(read(args.plan), args.repository, args.records)
    else:
        with args.records.open(encoding="utf-8") as log:
            result = report(read(args.plan), (decode(line) for line in log))
        write(args.report, result)
        for arm in ARMS:
            summary = result["arms"][arm]
            print(f"{arm} {summary['accepted']}/{summary['assigned']} accepted")


if __name__ == "__main__":
    main()
