"""Check the read-only program mount without starting any installed code."""
import hashlib
import json
import os
import pathlib
import sys

folder, agent, version = json.loads(pathlib.Path("spec.json").read_text())
root = pathlib.Path(folder)
if not root.is_absolute() or root.resolve() != root or not os.statvfs(root).f_flag & os.ST_RDONLY:
    sys.exit(78)


def regular(name):
    path = root / name
    if path.resolve() != path or not path.is_file():
        sys.exit(78)
    return path


def check(name, expected):
    digest = hashlib.sha256()
    with regular(name).open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    if digest.hexdigest() != expected:
        sys.exit(78)


if not os.access(regular("node" if agent == "dsh" else agent), os.X_OK):
    sys.exit(78)
if agent == "codex":
    if set(os.listdir(root)) != {"codex"}:
        sys.exit(78)
    check("codex", "3ac5e313f8700d02b43b3ed9cc29c5f3d57029f10d3d01b660b23584ba40392e")
elif agent == "pi":
    if (set(os.listdir(root)) != {"pi", "package.json", "theme"}
            or (root / "theme").is_symlink()
            or set(os.listdir(root / "theme")) != {"dark.json", "light.json"}):
        sys.exit(78)
    check("pi", "2d007aff676b071f630ec3e4f9aa8a2cff265a284cc83eac3a421e041bac6dbe")
    check("package.json", "a6fd11b09c565d411230d339989661b3e7a86c9bd7f1cdf1399ebff3d1c4325d")
    check("theme/dark.json", "e1f96982f8cb7d2a48eca7db03c9cb282cb1e14a243680cd855638ecd6a251b6")
    check("theme/light.json", "2dee6a4be7f765e7fd7728166b7ebf8c29e4ce313f8ec6b38ae50699e3abc2f3")
elif agent == "dsh":
    if set(os.listdir(root)) != {"node", "node_modules"}:
        sys.exit(78)
    prefix = "node_modules/@deepseek-ai/dsh/"
    regular(prefix + "lib/bin.js")
    if json.loads(regular(prefix + "package.json").read_text())["version"] != version:
        sys.exit(78)
else:
    sys.exit(78)
