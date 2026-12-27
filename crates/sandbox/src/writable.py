"""Trusted collection from a disposable Bubblewrap mount."""

import socket
import stat
import struct
import unicodedata

# The bootstrap gives the supervisor a handle to the private tmpfs, then
# disconnects. No control socket or host path reaches the untrusted command.
WRITABLE_START = """import os, socket, sys
directory = os.open('/workspace', os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
with socket.socket(fileno=os.dup(0)) as link:
    fds = [directory]
    if sys.argv[2:] == ['proxy']:
        listener = socket.socket()
        listener.bind(('127.0.0.1', 0))
        listener.listen(8)
        address = 'http://127.0.0.1:%d' % listener.getsockname()[1]
        for name in ('http_proxy', 'HTTP_PROXY', 'https_proxy', 'HTTPS_PROXY'):
            os.environ[name] = address
        fds.append(listener.fileno())
    socket.send_fds(link, [b'W'], fds)
    if len(fds) > 1:
        listener.close()
    if link.recv(1):
        raise RuntimeError()
os.close(directory)
source = '/hook-input' if sys.argv[2:] == ['hook'] else '/dev/null'
data = os.open(source, os.O_RDONLY)
os.dup2(data, 0)
os.close(data)
if sys.argv[2:] != ['hook']:
    os.dup2(1, 2)
os.execv('/bin/sh', ['/bin/sh', '-c', sys.argv[1]])
"""


# Tools write these while running or testing a project. The snapshot never
# includes them, so a new one is scratch output and not a proposed change.
# Leave out build and dist, which can also hold source files.
GENERATED = frozenset((
    "target", "node_modules", ".cache", "__pycache__", ".venv",
    ".next", ".pytest_cache", ".mypy_cache", ".ruff_cache",
))


def changes(root, files):
    # Bubblewrap and its PID namespace have exited. Resolve one component
    # at a time against pinned directories, never through shell output.
    before = dict(files)
    provided = {name.rsplit("/", i + 1)[0] for name in before for i in range(name.count("/"))}
    changed = []
    seen = set()
    count = names = size = 0
    remaining_entries = 2048 * 32

    def scan(directory, prefix, depth):
        nonlocal count, names, size, remaining_entries
        with os.scandir(directory) as entries:
            for entry in entries:
                name = entry.name
                if depth == 0 and name == ".git":
                    continue
                path = prefix + name
                key = path.casefold()
                remaining_entries -= 1
                if (depth >= 32 or remaining_entries < 0 or len(path.encode()) > 1024
                        or key in seen or name.casefold() == ".git"
                        or any(unicodedata.category(c) in ("Cc", "Cf") for c in name)):
                    raise ValueError()
                seen.add(key)
                meta = entry.stat(follow_symlinks=False)
                if stat.S_ISDIR(meta.st_mode):
                    if name in GENERATED and path not in provided:
                        continue
                    fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_DIRECTORY,
                                 dir_fd=directory)
                    try:
                        scan(fd, path + "/", depth + 1)
                    finally:
                        os.close(fd)
                    continue
                count += 1
                names += len(path.encode())
                size += meta.st_size
                if (not stat.S_ISREG(meta.st_mode) or meta.st_nlink != 1
                        or count > 2048 or names > 262144 or size > 33554432):
                    raise ValueError()
                fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK,
                             dir_fd=directory)
                with os.fdopen(fd, "rb") as stream:
                    data = stream.read(meta.st_size + 1)
                if len(data) != meta.st_size or b"\0" in data:
                    raise ValueError()
                if before.pop(path, None) != data.decode("utf-8"):
                    changed.append((path.encode(), data))

    scan(root, "", 0)
    if before:
        raise ValueError()
    return sorted(changed)


UNSUPPORTED = 0xFFFFFFFF


def writable(argv, handles, command, files, collect, proxied, limit, hook):
    # A separate empty, read-only mount reserves the repository metadata path.
    argv += ["--size", "4096", "--tmpfs", "/workspace/.git",
             "--remount-ro", "/workspace/.git"]
    with contextlib.ExitStack() as stack:
        supervisor, bootstrap = socket.socketpair()
        stack.enter_context(supervisor)
        stack.enter_context(bootstrap)
        extra = ["proxy"] if proxied else ["hook"] if hook else []
        child = subprocess.Popen(
            argv + inside(WRITABLE_START, command) + extra, pass_fds=handles,
            stdin=bootstrap, stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL if hook else None,
        )
        try:
            bootstrap.close()
            supervisor.settimeout(10)
            count = 2 if proxied else 1
            marker, fds, flags, _ = socket.recv_fds(supervisor, 1, count)
            if marker != b"W" or len(fds) != count or flags & socket.MSG_CTRUNC:
                for fd in fds:
                    os.close(fd)
                raise RuntimeError()
            stack.callback(os.close, fds[0])
            proxy = None
            if proxied:
                listener = stack.enter_context(socket.socket(fileno=fds[1]))
                proxy = Proxy(listener)
                stack.callback(proxy.close)
            supervisor.close()
            output = bytearray()
            try:
                code = supervise(child, output, proxy, limit)
            except TimeoutError:
                # Keep what the command printed so far, but none of its files.
                code, collect = 124, False
                note = b"\n[Stopped at the time limit of %d seconds. No file changes were saved.]" % limit
                del output[65536 - len(note):]
                output.extend(note)
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
            child.stdout.close()
        # The command already ran. Report its output even if its files cannot
        # be published, and publish none of them.
        report_changes(fds[0], files, collect, code, output)
    return 0


def report_changes(root, files, collect, code, output):
    proposed, count = [], 0
    if collect:
        try:
            proposed = changes(root, files)
            count = len(proposed)
        except (OSError, ValueError):
            count = UNSUPPORTED
    wire = sys.stdout.buffer
    wire.write(b"IW1" + struct.pack("<BI", code, len(output)) + output)
    wire.write(struct.pack("<I", count))
    for name, data in proposed:
        wire.write(name + b"\0")
        wire.write(data)
        wire.write(b"\0")
