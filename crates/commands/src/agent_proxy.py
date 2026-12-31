"""Host controller for the worker's private loopback model endpoint."""
import base64


def model_length(head, route, address, prefix):
    if len(head) > 16384:
        return None
    line, *headers = head.split(b"\r\n")
    if line != b"POST " + prefix + b"/" + route + b" HTTP/1.1":
        return None
    fields = {}
    for raw in headers:
        key, colon, value = raw.partition(b":")
        key = key.lower()
        if (not colon or not key.replace(b"-", b"").isalnum() or key in fields
                or key in (b"transfer-encoding", b"upgrade", b"expect")
                or any(c < 32 or c > 126 for c in value)):
            return None
        fields[key] = value.strip()
    size = fields.get(b"content-length", b"")
    mime = fields.get(b"content-type", b"").lower().partition(b";")[0]
    if (fields.get(b"host") != address or mime != b"application/json"
            or not size.isdigit() or len(size) > 7 or not 0 < int(size) <= 1048576):
        return None
    return int(size)


class AgentProxy(Proxy):
    # Single outstanding request. Drop every original header including auth.
    # Bound the cumulative wire alongside the independent ACP output bound.
    def __init__(self, listener, route, token):
        self.address = ("127.0.0.1:%d" % listener.getsockname()[1]).encode()
        self.prefix = ("/" + token + "/v1").encode()
        self.url = "http://" + (self.address + self.prefix).decode()
        self.route = route.encode("ascii")
        super().__init__(listener)
        self.budget = 8 * 1024 * 1024
        self.expected = None

    def read_size(self):
        return 65536

    def consume(self, block):
        if not block:
            return self.submit(b"")
        self.data.extend(block)
        if self.expected is None:
            head, sep, self.data = self.data.partition(b"\r\n\r\n")
            if not sep:
                if len(head) > 16384:
                    return self.submit(b"")
                self.data = head
                return
            self.expected = model_length(bytes(head), self.route, self.address, self.prefix)
        if self.expected is None or len(self.data) > self.expected:
            return self.submit(b"")
        if len(self.data) == self.expected:
            self.submit(self.data)

    def submit(self, body):
        self.waiting = True
        self.data = bytearray()
        self.expected = None
        self.budget -= len(body)
        if self.budget < 0:
            body = b""
        sys.stdout.buffer.write(b"P" + base64.b64encode(body) + b"\n")
        sys.stdout.buffer.flush()

    def reply(self, frame):
        if not self.waiting or frame[3:4] != b" " or not frame[:3].isdigit():
            raise RuntimeError()
        status = int(frame[:3])
        data = base64.b64decode(frame[4:], validate=True)
        reason = "OK" if status == 200 else "Rejected"
        head = (f"HTTP/1.1 {status} {reason}\r\nContent-Length: {len(data)}\r\n"
                "Content-Type: text/event-stream\r\nConnection: close\r\n\r\n")
        self.response = memoryview(head.encode("ascii") + data)
        self.waiting = False
        self.deadline = time.monotonic() + 5


class TaskProxy(Proxy):
    """One bounded JSON-RPC line per private connection. No upstream route."""
    def __init__(self, listener):
        super().__init__(listener)
        self.remaining = 64

    def read_size(self):
        return 16385 - len(self.data)

    def consume(self, block):
        self.data.extend(block)
        if not block or len(self.data) > 16384:
            return self.close()
        if b"\n" in self.data:
            if self.data.count(b"\n") != 1 or not self.data.endswith(b"\n"):
                return self.close()
            self.waiting = True
            sys.stdout.buffer.write(b"M" + base64.b64encode(self.data[:-1]) + b"\n")
            sys.stdout.buffer.flush()

    def submit(self, _):
        self.close()

    def reply(self, frame):
        if not self.waiting:
            raise RuntimeError()
        data = base64.b64decode(frame, validate=True)
        if len(data) > 65536 or b"\n" in data:
            raise RuntimeError()
        self.response = memoryview(data + b"\n")
        self.waiting = False
        self.deadline = time.monotonic() + 5
