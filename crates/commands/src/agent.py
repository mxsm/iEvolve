"""Framed local agent bridge with per-run working paths and model endpoint."""

AGENT_START = """import json, os, socket, sys
args, env, proxy, task = json.loads(sys.argv[1])
root = os.open('.', os.O_DIRECTORY | os.O_NOFOLLOW)
with socket.socket(fileno=os.dup(0)) as link:
    if proxy:
        with socket.socket() as server:
            server.bind(('127.0.0.1', 0))
            os.environ['IEVOLVE_MODEL_URL'] = 'http://127.0.0.1:%d/%s/v1' % (
                server.getsockname()[1], os.environ.pop('IEVOLVE_ROUTE'))
            server.listen(4)
            if task:
                with open(os.path.join(os.environ['TMPDIR'], 'ievolve-mcp.py'), 'x') as program:
                    program.write(task)
                with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as mcp:
                    mcp.bind(os.path.join(os.environ['TMPDIR'], 'ievolve-mcp.sock'))
                    mcp.listen(2)
                    socket.send_fds(link, [b'A'], [root, server.fileno(), mcp.fileno()])
            else:
                socket.send_fds(link, [b'A'], [root, server.fileno()])
    else:
        socket.send_fds(link, [b'A'], [root])
os.close(root)
os.environ.update(env)
os.execvpe(args[0], args, os.environ)
"""


def local_request(line):
    # Translate only controller-owned protocol fields. User prompts, tool
    # arguments, diffs and model bytes may contain literal paths.
    try:
        request = json.loads(line)
    except ValueError:
        return line
    if not isinstance(request, dict) or request.get("method") not in ("session/new", "thread/start"):
        return line
    params = request.get("params", {})
    if params.get("cwd") == "/workspace":
        params["cwd"] = os.getcwd()
    for server in params.get("mcpServers", []):
        if server.get("name") == "ievolve" and server.get("args", [])[-1:] == ["/tmp/ievolve-mcp.py"]:
            server["args"][-1] = os.path.join(os.environ["TMPDIR"], "ievolve-mcp.py")
    return json.dumps(request, ensure_ascii=False).encode()


def worker_reply(line, proxy):
    # Clients speak in project-relative paths or the stable virtual root.
    if not line.startswith(b"{"):
        return line
    try:
        reply = json.loads(line)
    except ValueError:
        return line
    if not isinstance(reply, dict):
        return line
    changed = False
    work = os.getcwd()
    result = reply.get("result")
    if isinstance(result, dict):
        for obj in (result, result.get("thread")):
            if isinstance(obj, dict) and obj.get("cwd") == work:
                obj["cwd"] = "/workspace"
                changed = True
    params = reply.get("params")
    if isinstance(params, dict) and reply.get("method") in (
            "item/fileChange/requestApproval", "item/started", "item/completed"):
        item = params.get("item", params)
        if isinstance(item, dict):
            for change in item.get("changes", []):
                if isinstance(change, dict) and str(change.get("path")).startswith(work + "/"):
                    change["path"] = "/workspace" + change["path"][len(work):]
                    changed = True
    if proxy and reply.get("command") == "get_state" and isinstance(reply.get("data"), dict):
        model = reply["data"].get("model")
        if isinstance(model, dict) and model.get("baseUrl") == proxy.url:
            model["baseUrl"] = "http://127.0.0.1:8080/v1"
            changed = True
    return json.dumps(reply, ensure_ascii=False).encode() if changed else line


def relay(child, channel, limit, proxy, mcp):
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
        if proxy and not closing:
            proxy.register(poll)
        if mcp and not closing:
            mcp.register(poll)
        ready = dict(poll.poll(25))
        if mcp and not closing:
            mcp.step(ready)
        if proxy and not closing:
            proxy.step(ready)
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
                    # The app server drains its stdio driver after the last
                    # unsubscribe. Never extend the original task deadline.
                    drain = 10 if proxy and proxy.route == b"responses" else 3
                    deadline = min(deadline, time.monotonic() + drain)
                    closing = True
                    break
                if mcp and frame[:1] == b'T':
                    mcp.reply(frame[1:])
                    continue
                if proxy and frame[:1] == b'R':
                    proxy.reply(frame[1:])
                    continue
                if frame[:1] != b'A':
                    return 125
                outgoing.extend(local_request(frame[1:]) + b'\n')
            if len(incoming) > 1500000 or len(outgoing) > 262144:
                return 125
        if outgoing and channel.fileno() in ready:
            try:
                del outgoing[:channel.send(outgoing)]
            except BlockingIOError:
                pass
            except ConnectionError:
                outgoing.clear()
        if closing and not outgoing and channel.fileno() >= 0:
            with contextlib.suppress(OSError):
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
                wire.write(b'A' + worker_reply(line.rstrip(b'\r'), proxy) + b'\n')
            if len(lines) > 1048576:
                return 125


def agent(argv, command, files, limit):
    token = os.urandom(24).hex()
    os.environ["IEVOLVE_ROUTE"] = token
    with contextlib.ExitStack() as stack:
        channel, bootstrap = socket.socketpair()
        stack.enter_context(channel)
        stack.enter_context(bootstrap)
        child = subprocess.Popen(argv + [AGENT_START, command],
                                 stdin=bootstrap, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        try:
            bootstrap.close()
            channel.settimeout(8)
            route, task = json.loads(command)[2:]
            count = 3 if task else 2 if route else 1
            tag, fds, flags, _ = socket.recv_fds(channel, 1, count)
            for fd in fds:
                stack.callback(os.close, fd)
            if tag != b'A' or len(fds) != count or flags & socket.MSG_CTRUNC:
                raise RuntimeError()
            proxy = None
            if count >= 2:
                listener = stack.enter_context(socket.socket(fileno=os.dup(fds[1])))
                proxy = AgentProxy(listener, route, token)
                stack.callback(proxy.close)
            mcp = None
            if task:
                stream = stack.enter_context(socket.socket(fileno=os.dup(fds[2])))
                mcp = TaskProxy(stream)
                stack.callback(mcp.close)
            code = relay(child, channel, limit, proxy, mcp)
        finally:
            stop(child)
            child.stdout.close()
        sys.stdout.buffer.write(b'Z\n')
        report_changes(fds[0], files, True, code, b'')
    # The worker and all listeners are closed. Its report can race a final
    # controller write in transit. Keep the input pipe open for
    # that write until Process.wait closes it. Never dispatch late frames.
    sys.stdout.buffer.flush()
    end = time.monotonic() + 2
    poll = select.poll()
    poll.register(0, select.POLLIN)
    while time.monotonic() < end:
        if poll.poll(50) and not os.read(0, 65536):
            break
    return 0
