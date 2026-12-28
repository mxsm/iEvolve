"""Check the recorded desktop edit in a disposable project, without a provider."""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile

FIXTURE = Path(__file__).resolve().parent / "fixtures" / "inflection"
ORIGINAL = "3eeadd908156ae9ef339e936174b9188ec5a4e4f5316796d1dc47ef256d7f034"
EDITED = "106d0a8efeeb20917ea8013950bf5f24059fc82ed8658f394eaaedf29c2e632e"
LINE = b"_irregular('passerby', 'passersby')\n"


def snapshot(folder):
    return {f.name: hashlib.sha256(f.read_bytes()).hexdigest() for f in folder.iterdir()}


def check(folder, full, expected):
    command = [sys.executable, "-I", "-B"]
    if full:
        command += [
            "-c", "import os, sys, pytest; sys.path.insert(0, os.getcwd()); "
            "sys.exit(pytest.main(sys.argv[1:]))",
            "-p", "no:cacheprovider", "-q", "--tb=short", "test_inflection.py",
            "test_passersby.py",
        ]
    else:
        command += ["-S", "test_passersby.py"]
    result = subprocess.run(
        command, cwd=folder, stderr=subprocess.STDOUT, stdout=subprocess.PIPE,
        env={**os.environ, "PYTEST_DISABLE_PLUGIN_AUTOLOAD": "1"}, timeout=120, text=True,
    )
    print(result.stdout)
    if result.returncode != expected or not all(
        phrase in result.stdout for phrase in expected_output(full, expected)
    ):
        raise RuntimeError("Unexpected test outcome")


def expected_output(full, failed):
    if full:
        return ["4 failed, 451 passed"] if failed else ["455 passed"]
    return ["Ran 5 tests", "FAILED (failures=4)" if failed else "OK"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--full", action="store_true", help="Include the upstream suite with pytest")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as work:
        project = Path(work)
        for source in FIXTURE.iterdir():
            if source.is_file():
                (project / source.name).write_bytes(source.read_bytes().replace(b"\r\n", b"\n"))
        original = snapshot(project)
        if original["inflection.py"] != ORIGINAL:
            raise RuntimeError("Wrong start revision")
        check(project, args.full, 1)
        target = project / "inflection.py"
        start = target.read_bytes()
        for step in ["edit", "undo", "redo"]:
            restore = step == "undo"
            target.write_bytes(start if restore else start + LINE)
            expected = original if restore else {**original, target.name: EDITED}
            if snapshot(project) != expected:
                raise RuntimeError(f"Unexpected changes after {step}")
        check(project, args.full, 0)
        if snapshot(project) != expected:
            raise RuntimeError("Tests altered the project")
        print("Verified the one-line edit, undo and redo.")


if __name__ == "__main__":
    main()
