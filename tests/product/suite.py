"""Run the reviewed offline product tasks against one trusted Git commit."""
from __future__ import annotations

import argparse
from collections import Counter
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
MANIFEST = HERE / "v1.json"
# Review any new target before opting it into --include-ignored. A path or
# command supplied by a result file can never be used as an executable.
V1 = "dde791b89712593e6bb7e1b2a958c68c18b66b18c6e5170027b3814e91e5b7ac"
FAMILIES = ("navigation", "context", "verification", "recovery", "memory", "environment")
STATES = ("passed", "failed", "unavailable", "missing", "timeout")
CRATES = ("tools", "runtime", "sandbox")
TIME_LIMIT = 60


def digest(value):
    data = json.dumps(value, sort_keys=True, separators=(",", ":")).encode()
    return hashlib.sha256(data).hexdigest()


def validate(data):
    if data.get("version") != 1 or data.get("suite") != "product-regression":
        raise ValueError("Unknown suite")
    cases = data["cases"]
    if Counter(c["family"] for c in cases) != {k: 5 for k in FAMILIES}:
        raise ValueError("Expected five tasks in each of six families")
    if len({c["id"] for c in cases}) != 30 or len({(c["crate"], c["test"]) for c in cases}) != 30:
        raise ValueError("Duplicated task or host test")
    for case in cases:
        if not all(case[field].strip() for field in ("initial", "actions", "check")):
            raise ValueError("Incomplete task")
        target = case["test"]
        if (case["executor"] not in ("host", "linux", "sandbox")
                or case["crate"] not in CRATES or not re.fullmatch(r"\w+(?:::\w+)+", target)
                or any(s in target for s in ("holdout", "learning", "live_", "record_", "practice"))):
            raise ValueError("Expected a public offline host test")
    if digest(data) != V1:
        raise ValueError("Unreviewed v1 manifest")
    return cases


def load():
    return validate(json.loads(MANIFEST.read_text(encoding="utf-8")))


def clean_env():
    # Rustup and the offline Cargo cache need the user's tool locations.
    keys = {"PATH", "HOME", "USERPROFILE", "SYSTEMROOT", "COMSPEC", "PATHEXT",
            "TEMP", "TMP", "TMPDIR", "LOCALAPPDATA", "APPDATA", "LANG", "LC_ALL",
            "SYSTEMDRIVE", "WINDIR", "PROGRAMDATA", "PROGRAMFILES", "PROGRAMFILES(X86)",
            "PROGRAMW6432", "COMMONPROGRAMFILES", "COMMONPROGRAMFILES(X86)", "COMMONPROGRAMW6432",
            "PROCESSOR_ARCHITECTURE", "LIB", "INCLUDE", "LIBPATH", "VCTOOLSINSTALLDIR",
            "VCINSTALLDIR", "VSINSTALLDIR", "WINDOWSSDKDIR", "WINDOWSSDKVERSION",
            "CARGO_HOME", "RUSTUP_HOME", "CARGO_TARGET_DIR", "CARGO_BUILD_JOBS",
            "CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG", "CARGO_INCREMENTAL"}
    env = {k: v for k, v in os.environ.items() if k.upper() in keys}
    env.update(CARGO_NET_OFFLINE="true", CARGO_TERM_COLOR="never", GIT_NO_REPLACE_OBJECTS="1")
    return env


@contextmanager
def snapshot(repository, revision):
    """Export committed files only. No branch switch or access to working edits."""
    if not re.fullmatch("[a-f0-9]{40}", revision):
        raise ValueError("Pass a full lowercase commit SHA")
    with tempfile.TemporaryDirectory(prefix="product-") as parent:
        root = Path(parent) / "source"
        root.mkdir()
        archive = Path(parent) / "source.tar"
        command = ["git", "-C", str(repository)]
        options = dict(check=True, timeout=120, env=clean_env(), stderr=subprocess.DEVNULL)
        resolved = subprocess.run(
            [*command, "rev-parse", "--verify", revision + "^{commit}"],
            stdout=subprocess.PIPE, **options,
        )
        if resolved.stdout.decode("ascii").strip() != revision:
            raise ValueError("Expected a commit")
        subprocess.run([*command, "archive", "--format=tar", "-o", archive, revision], **options)
        with tarfile.open(archive) as tree:
            if any(not (m.isdir() or m.isfile()) for m in tree):
                raise ValueError("Unsupported archive entry")
            tree.extractall(root, filter="data")
        yield root


def command(root, args, timeout):
    return subprocess.run(
        args, cwd=root, env=clean_env(), timeout=timeout, stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, errors="replace",
    )


def build(root, crate):
    args = ["cargo", "test", "--locked", "--offline", "--lib", "--no-run",
            "--message-format=json", "-p", "ievolve-" + crate]
    result = command(root, args, 1800)
    if result.returncode:
        return None
    found = []
    for line in result.stdout.splitlines():
        artifact = json.loads(line)
        if (artifact.get("reason") == "compiler-artifact" and artifact.get("executable")
                and artifact["target"]["name"] == "ievolve_" + crate
                and artifact["profile"]["test"]):
            found.append(Path(artifact["executable"]))
    return found[0] if len(found) == 1 and found[0].is_file() else None


def classify(target, result):
    """Treat zero tests, ignored tests and success claims as non-passes."""
    if result.returncode:
        return "failed", "host-check"
    rows = result.stdout.splitlines()
    if any(row.startswith("test result: ok. 0 passed;") for row in rows):
        return "missing", "no-exact-execution"
    verdict = "test " + target + " ... ok"
    summary = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;"
    if rows.count(verdict) != 1 or sum(row.startswith(summary) for row in rows) != 1:
        return "failed", "unconfirmed-execution"
    return "passed", "host-check"


def run_test(root, binary, target, *, local=False, limit=TIME_LIMIT):
    args = [binary, "--exact", target, "--format", "pretty", "--color", "never"]
    if local:
        args.append("--include-ignored")
    try:
        return classify(target, command(root, args, limit))
    except subprocess.TimeoutExpired:
        return "timeout", "case-deadline"
    except OSError:
        return "unavailable", "test-binary"


def runner_ready(root, binary):
    if not sys.platform.startswith("linux"):
        return "linux-required"
    if not all(shutil.which(name) for name in ("python3", "gcc")):
        return "runner-programs"
    if not binary:
        return "runner-build"
    try:
        helper = command(root, ["cargo", "build", "--locked", "--offline", "-p", "ievolve-process"], 900)
        if helper.returncode:
            return "process-build"
        target = ("tests::relative_writes_stay_in_the_disposable_copy" if (root / "crates/commands").is_dir()
                  else "tests::self_check_runs_all_four_probes")
        status, _ = run_test(root, binary, target, local=True)
        return None if status == "passed" else "runner-check"
    except (OSError, subprocess.TimeoutExpired):
        return "runner-setup"


class Harness:
    def __init__(self, root):
        self.root = root
        self.binaries = {}
        self.blocked = {}
        for crate in CRATES:
            try:
                # The frozen v1 assignments retain their original crate labels.
                package = "commands" if crate == "sandbox" and (root / "crates/commands").is_dir() else crate
                self.binaries[crate] = build(root, package)
                if not self.binaries[crate]:
                    self.blocked[crate] = "offline-build"
            except (OSError, ValueError, subprocess.TimeoutExpired):
                self.blocked[crate] = "build-setup"
        self.runner = runner_ready(root, self.binaries.get("sandbox"))

    def evaluate(self, case):
        crate = case["crate"]
        if crate in self.blocked:
            return "unavailable", self.blocked[crate]
        if case["executor"] == "linux" and not sys.platform.startswith("linux"):
            return "unavailable", "linux-required"
        local = case["executor"] == "sandbox"
        if local and self.runner:
            return "unavailable", self.runner
        return run_test(self.root, self.binaries[crate], case["test"], local=local)


def summarize(rows):
    totals = Counter(row["status"] for row in rows)
    if totals.keys() - set(STATES):
        raise ValueError("Unknown verdict")
    return {"assigned": len(rows), **{k: totals[k] for k in STATES}}


def run(cases, revision, evaluate):
    results = []
    for case in cases:
        status, reason = evaluate(case)
        results.append({"id": case["id"], "family": case["family"], "status": status, "reason": reason})
    return {
        "suite": "product-regression", "version": 1, "manifest": V1,
        "revision": revision, "mode": "offline", "platform": sys.platform,
        "live_model_calls": 0, "live_cost_usd": 0, "summary": summarize(results),
        "families": {f: summarize([r for r in results if r["family"] == f]) for f in FAMILIES},
        "results": results,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--revision", required=True, help="full trusted Git commit SHA")
    parser.add_argument("--repository", type=Path, default=ROOT)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    cases = load()
    if not re.fullmatch("[a-f0-9]{40}", args.revision):
        parser.error("Expected a full commit SHA")
    try:
        with snapshot(args.repository, args.revision) as root:
            report = run(cases, args.revision, Harness(root).evaluate)
    except (OSError, subprocess.SubprocessError, tarfile.TarError, ValueError):
        report = run(cases, args.revision, lambda _: ("unavailable", "source-setup"))
    args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(report["summary"]))
    return int(report["summary"]["passed"] != len(cases))


if __name__ == "__main__":
    raise SystemExit(main())
