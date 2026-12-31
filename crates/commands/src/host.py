"""Local command and protocol bridge. Rust owns the disposable directory."""
import contextlib
import json
import os
import pathlib
import select
import subprocess
import sys
import signal
import time


PRIVATE = frozenset((
    ".ssh", ".aws", ".azure", ".gnupg", ".kube", ".docker", ".config", ".ievolve",
    ".private", "private", "secrets", ".secrets", ".env", ".git", "keyrings", ".netrc",
    ".npmrc", ".pypirc", ".pgpass", ".git-credentials", "auth.json",
))


def private(name):
    name = name.lower()
    return name in PRIVATE or name.startswith(("credentials", "id_rsa", "id_ed25519"))


def usable(path):
    """Accept a tool folder chosen by the user. Refuse whole home directories,
    system folders, Windows drives, links and folders that hold credentials."""
    parts = path.split("/")[1:]
    depth = {"opt": 2, "usr": 3, "root": 3, "home": 4}.get(parts[0] if parts else "")
    if (not path.startswith("/") or depth is None or len(parts) < depth
            or parts[0] == "usr" and parts[1] not in ("local", "lib", "share")
            or parts[:3] == ["usr", "lib", "wsl"] or any(map(private, parts))):
        return False
    try:
        return (os.path.realpath(path) == path and os.path.isdir(path)
                and not any(map(private, os.listdir(path))))
    except OSError:
        return False


def prepare(files, tools):
    root = pathlib.Path.cwd()
    if root.parent != pathlib.Path("/tmp") or not root.name.startswith("ievolve-"):
        raise ValueError()
    for directory in ("work", "tmp", "home"):
        (root / directory).mkdir(mode=0o700)
    for name, text in files:
        if any(part in ("", ".", "..") for part in name.split("/")):
            raise ValueError()
        path = root / "work" / name
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("x", encoding="utf-8") as stream:
            stream.write(text)
    programs = [p if p.endswith("/bin") else p + "/bin" for p in tools if usable(p)]
    host = os.environ.pop("IEVOLVE_HOST")
    os.chdir(root / "work")
    os.environ.clear()
    os.environ.update(PATH=":".join(programs + ["/usr/bin", "/bin"]), LANG="C.UTF-8",
                      HOME=str(root / "home"), TMPDIR=str(root / "tmp"),
                      GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null")
    return [host, "/usr/bin/python3", "-I", "-S", "-B", "-c"]


def stop(child):
    if child.poll() is None:
        child.send_signal(signal.SIGURG)
        child.wait(timeout=3)


# Neither the process name nor a host path is taken from a model argument.
START = """import os, sys
os.dup2(1, 2)
os.write(1, b'IEVOLVE-START\\n')
os.execv('/bin/sh', ['/bin/sh', '-c', sys.argv[1]])
"""

# Receive the selected values on the private pipe, never via argv. The
# controller waits for START before sending the first protocol frame.
STDIO = """import json, os, shutil, sys
args, env = json.loads(sys.stdin.buffer.readline(65536))
program = shutil.which(args[0])
if not program:
    sys.exit(127)
os.write(1, b'IEVOLVE-START\\n')
os.execve(program, args, env)
"""

def drain(pipe, output):
    block = os.read(pipe.fileno(), 65536)
    if block:
        output.extend(block[:65536 - len(output)])
    else:
        pipe.close()


def supervise(child, output=None, proxy=None, limit=None, initial=b""):
    # EOF from the controller stops the entire supervised command.
    pending = bytearray(initial)
    deadline = None if limit is None else time.monotonic() + limit
    if child.stdin:
        os.set_blocking(child.stdin.fileno(), False)
    try:
        while child.poll() is None:
            if deadline is not None and time.monotonic() >= deadline:
                raise TimeoutError()
            # A full snapshot can place the child pipes above FD_SETSIZE.
            poll = select.poll()
            poll.register(0, select.POLLIN)
            if pending:
                poll.register(child.stdin, select.POLLOUT)
            capture = child.stdout and not child.stdout.closed
            if capture:
                poll.register(child.stdout, select.POLLIN)
            if proxy:
                proxy.register(poll)
            ready = dict(poll.poll(20))
            if capture and child.stdout.fileno() in ready:
                drain(child.stdout, output)
            if 0 in ready:
                data = os.read(0, 65536 if proxy else 4096)
                if proxy:
                    proxy.receive(data)
                elif not data or not child.stdin or len(pending) + len(data) > 65536:
                    return 130
                else:
                    pending.extend(data)
            if proxy:
                proxy.step(ready)
            if pending and child.stdin.fileno() in ready:
                del pending[:os.write(child.stdin.fileno(), pending)]
        if proxy and proxy.waiting:
            raise RuntimeError()
        while child.stdout and not child.stdout.closed:
            drain(child.stdout, output)
        return child.returncode if child.returncode >= 0 else 128 - child.returncode
    finally:
        stop(child)


def run():
    command, background, files, limit, *hook = json.loads(sys.stdin.buffer.readline())
    if hook and (len(hook) != 1 or background or sys.argv[1] not in ("collect", "discard")
                 or len(hook[0].encode()) > 65536):
        raise ValueError()
    argv = prepare(files, sys.argv[2:])
    mode = sys.argv[1].removeprefix("proxy-")
    if mode == "agent":
        return agent(argv, command, files, limit)
    if mode in ("collect", "discard"):
        if hook:
            (pathlib.Path(os.environ["TMPDIR"]) / "hook-input").write_text(hook[0])
        return writable(argv, command, files, mode == "collect",
                        mode != sys.argv[1], limit, bool(hook))
    stdio = mode == "stdio"
    child = subprocess.Popen(
        argv + ([STDIO, ""] if stdio else [START, command]),
        stdin=subprocess.PIPE if background else subprocess.DEVNULL,
    )
    if stdio:
        return supervise(child, initial=command.encode() + b"\n")
    return supervise(child)


if sys.argv[1] == "tools":
    print("IEVOLVE-TOOLS")
    print("\n".join(path for path in sys.argv[2:] if not usable(path)))
else:
    sys.exit(run())
