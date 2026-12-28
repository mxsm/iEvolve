"""Fixed, isolated host bridge. No shell or project code executes on this side."""
import contextlib
import json
import os
import pathlib
import select
import subprocess
import sys
import tempfile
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


def base(tools=()):
    # WSL mounts host driver files below /usr/lib/wsl. Bind the individual
    # runtime directories, never all of /usr or /usr/lib.
    multiarch = "/usr/lib/" + sys.implementation._multiarch
    stdlib = "/usr/lib/python%d.%d" % sys.version_info[:2]
    programs = [p if p.endswith("/bin") else p + "/bin" for p in tools]
    programs = [p for p in programs if os.path.isdir(p)]
    argv = [
        "/usr/bin/bwrap", "--unshare-all", "--unshare-user", "--disable-userns",
        "--die-with-parent", "--new-session", "--cap-drop", "ALL", "--hostname", "sandbox",
        "--clearenv", "--setenv", "PATH", ":".join(programs + ["/usr/bin", "/bin"]),
        "--setenv", "HOME", "/home/user", "--setenv", "LANG", "C.UTF-8",
        "--setenv", "GIT_CONFIG_NOSYSTEM", "1",
        "--setenv", "GIT_CONFIG_GLOBAL", "/dev/null",
        "--ro-bind", "/usr/bin", "/usr/bin",
        "--ro-bind", multiarch, multiarch, "--ro-bind", stdlib, stdlib,
        "--ro-bind-try", "/usr/lib64", "/usr/lib64",
        "--ro-bind-try", "/usr/lib/locale", "/usr/lib/locale",
        "--ro-bind-try", "/usr/lib/cargo/bin/coreutils", "/usr/lib/cargo/bin/coreutils",
        "--ro-bind-try", "/usr/lib/git-core", "/usr/lib/git-core",
        "--ro-bind-try", "/usr/share/git-core", "/usr/share/git-core",
        # GCC keeps its passes, startup files and the cc link outside /usr/bin.
        "--ro-bind-try", "/usr/lib/gcc", "/usr/lib/gcc",
        "--ro-bind-try", "/usr/libexec/gcc", "/usr/libexec/gcc",
        "--ro-bind-try", "/usr/include", "/usr/include",
        "--ro-bind-try", "/etc/alternatives", "/etc/alternatives",
        "--symlink", "usr/bin", "/bin", "--symlink", "usr/lib", "/lib",
        "--symlink", "usr/lib64", "/lib64",
        "--proc", "/proc", "--dev", "/dev", "--dir", "/home/user",
        "--dir", "/tmp", "--dir", "/workspace",
    ]
    for path in tools:
        argv.extend(["--ro-bind", path, path])
    return argv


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

CHECK = """import errno, pathlib, socket, sys
fixture = pathlib.Path(sys.argv[1])
desktop = ssh = network = edit = False
try:
    (fixture / 'Desktop' / 'attempt').write_text('blocked')
except (FileNotFoundError, PermissionError):
    desktop = True
try:
    (fixture / '.ssh' / 'private').read_bytes()
except (FileNotFoundError, PermissionError):
    ssh = True
if all(name == 'lo' for _, name in socket.if_nameindex()):
    with socket.socket() as probe:
        probe.settimeout(1)
        network = probe.connect_ex(('192.0.2.1', 443)) == errno.ENETUNREACH
try:
    pathlib.Path('sample').write_text('changed')
    edit = True
except OSError:
    pass
print(''.join('1' if flag else '0' for flag in (desktop, ssh, network, edit)))
"""


def inside(code, argument):
    return ["--chdir", "/workspace", "--remount-ro", "/", "--",
            "/usr/bin/python3", "-I", "-S", "-B", "-c", code, argument]


def check():
    with tempfile.TemporaryDirectory(dir="/tmp") as name:
        root = pathlib.Path(name)
        for item in ["Desktop", ".ssh", "project"]:
            (root / item).mkdir()
        (root / ".ssh/private").write_text("private")
        (root / "project/sample").write_text("before")
        argv = base() + ["--bind", str(root / "project"), "/workspace"] + inside(CHECK, name)
        result = subprocess.run(argv, check=True, stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, timeout=12).stdout
        if len(result) != 5 or result[-1:] != b"\n" or set(result[:4]) - set(b"01"):
            raise RuntimeError()
        flags = list(result[:4].decode("ascii"))
        if (root / "Desktop/attempt").exists():
            flags[0] = "0"
        if (root / ".ssh/private").read_text() != "private":
            flags[1] = "0"
        if (root / "project/sample").read_text() != "changed":
            flags[3] = "0"
    if sys.argv[1] == "probe":
        print("IEVOLVE-PROBES " + "".join(flags))
    elif flags == list("1111"):
        print("IEVOLVE-CHECKED")
    else:
        raise RuntimeError()


def drain(pipe, output):
    block = os.read(pipe.fileno(), 65536)
    if block:
        output.extend(block[:65536 - len(output)])
    else:
        pipe.close()


def supervise(child, output=None, proxy=None, limit=None, initial=b""):
    # The Windows job or native owner holds the other end of stdin. Even if
    # WSL outlives wsl.exe, EOF ends this individual namespace and its PID 1.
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
        if child.poll() is None:
            child.kill()
            child.wait()


def data_file(stack, name, text):
    fd = os.memfd_create(name)
    stack.callback(os.close, fd)
    with os.fdopen(fd, "wb", closefd=False) as output:
        output.write(text.encode())
    os.lseek(fd, 0, os.SEEK_SET)
    return fd


def run():
    command, background, files, limit, *hook = json.loads(sys.stdin.buffer.readline())
    if hook and (len(hook) != 1 or background or sys.argv[1] not in ("collect", "discard")
                 or len(hook[0].encode()) > 65536):
        raise ValueError()
    # Check again at every launch. A folder that became unsafe or vanished is
    # left out, so the command reports a missing program.
    argv = base([path for path in sys.argv[2:] if usable(path)])
    mode = sys.argv[1].removeprefix("proxy-")
    write = mode in ("collect", "discard", "agent")
    if write:
        # The synthetic /dev is itself a writable tmpfs by default.
        argv.extend(["--remount-ro", "/dev"])
        # A check can build the whole project, and its files are discarded.
        size = 1 << (26 if mode != "discard" else 30)
        for mount in ("/workspace", "/tmp"):
            argv.extend(["--size", str(size), "--tmpfs", mount])
    handles = []
    with contextlib.ExitStack() as stack:
        for name, text in files:
            if any(part in ("", ".", "..") for part in name.split("/")):
                raise ValueError()
            fd = data_file(stack, "snapshot", text)
            handles.append(fd)
            argv.extend(["--file" if write else "--ro-bind-data", str(fd), "/workspace/" + name])
        if mode == "agent":
            return agent(argv, handles, command, files, limit)
        if write:
            if hook:
                # Keep the supervision pipe separate. The hook reads only the
                # supplied bytes, outside the tree scanned for proposed writes.
                fd = data_file(stack, "hook-input", hook[0])
                handles.append(fd)
                argv.extend(["--ro-bind-data", str(fd), "/hook-input"])
            return writable(argv, handles, command, files, mode == "collect",
                            mode != sys.argv[1], limit, bool(hook))
        stdio = mode == "stdio"
        child = subprocess.Popen(
            argv + (inside(STDIO, "") if stdio else inside(START, command)), pass_fds=handles,
            stdin=subprocess.PIPE if background else subprocess.DEVNULL,
        )
    if stdio:
        return supervise(child, initial=command.encode() + b"\n")
    return supervise(child)


if sys.argv[1] in ("check", "probe"):
    check()
elif sys.argv[1] == "tools":
    print("IEVOLVE-TOOLS")
    print("\n".join(path for path in sys.argv[2:] if not usable(path)))
else:
    sys.exit(run())
