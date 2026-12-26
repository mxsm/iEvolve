"""A trusted, framed agent bridge. No host path is writable from the namespace."""

AGENT_START = """import json, os, socket, sys
root = os.open('/workspace', os.O_DIRECTORY | os.O_NOFOLLOW)
with socket.socket(fileno=os.dup(0)) as link:
    socket.send_fds(link, [b'A'], [root])
os.close(root)
args, env = json.loads(sys.argv[1])
os.environ.update(env)
os.execvpe(args[0], args, os.environ)
"""


def relay(child, channel, limit):
    deadline = time.monotonic() + limit / 1000
    incoming, outgoing, lines = bytearray(), bytearray(), bytearray()
    total = 0
    closing = False
    channel.setblocking(False)
    wire = sys.stdout.buffer
    wire.write(b'IEVOLVE-START\n')
    while True:
        if time.monotonic() >= deadline:
            return 124
        poll = select.poll()
        if not closing:
            poll.register(0, select.POLLIN)
        if outgoing:
            poll.register(channel, select.POLLOUT)
        poll.register(child.stdout, select.POLLIN)
        ready = dict(poll.poll(25))
        if 0 in ready:
            block = os.read(0, 65536)
            if not block:
                return 130
            incoming.extend(block)
            while b'\n' in incoming:
                frame, _, tail = incoming.partition(b'\n')
                incoming = tail
                if frame == b'K':
                    return 137
                if frame == b'Q':
                    deadline = min(deadline, time.monotonic() + 3)
                    closing = True
                    break
                if frame[:1] != b'A':
                    return 125
                outgoing.extend(frame[1:] + b'\n')
            if len(incoming) + len(outgoing) > 262144:
                return 125
        if outgoing and channel.fileno() in ready:
            try:
                del outgoing[:channel.send(outgoing)]
            except BlockingIOError:
                pass
            except ConnectionError:
                outgoing.clear()
        if closing and not outgoing and channel.fileno() >= 0:
            channel.shutdown(socket.SHUT_WR)
            channel.close()
        if child.stdout.fileno() in ready:
            block = os.read(child.stdout.fileno(), 65536)
            if not block:
                try:
                    rc = child.wait(timeout=max(0.01, min(1, deadline - time.monotonic())))
                    return rc if rc >= 0 else 128 - rc
                except subprocess.TimeoutExpired:
                    return 124
            lines.extend(block)
            while b'\n' in lines:
                line, _, lines = lines.partition(b'\n')
                total += len(line) + 2
                if len(line) > 1048576 or total > 4194304:
                    return 125
                wire.write(b'A' + line.rstrip(b'\r') + b'\n')
            if len(lines) > 1048576:
                return 125


def agent(argv, handles, command, files, limit):
    argv += ["--size", "4096", "--tmpfs", "/workspace/.git", "--remount-ro", "/workspace/.git",
             "--size", str(1 << 26), "--tmpfs", "/home/user"]
    with contextlib.ExitStack() as stack:
        channel, bootstrap = socket.socketpair()
        stack.enter_context(channel)
        stack.enter_context(bootstrap)
        child = subprocess.Popen(argv + inside(AGENT_START, command), pass_fds=handles,
                                 stdin=bootstrap, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        try:
            bootstrap.close()
            channel.settimeout(8)
            tag, fds, flags, _ = socket.recv_fds(channel, 1, 1)
            for fd in fds:
                stack.callback(os.close, fd)
            if tag != b'A' or len(fds) != 1 or flags & socket.MSG_CTRUNC:
                raise RuntimeError()
            code = relay(child, channel, limit)
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
            child.stdout.close()
        sys.stdout.buffer.write(b'Z\n')
        report_changes(fds[0], files, True, code, b'')
    return 0
