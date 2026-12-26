"""Per-command adapter for a listening socket bound inside the namespace."""
import time


def get_target(data):
    # Never forward request headers, a body, a tunnel or a second request.
    # An empty target asks Rust to audit a refusal, never to fetch a URL.
    if len(data) > 16384 or not data.endswith(b"\r\n\r\n"):
        return b""
    first, *headers = data[:-4].split(b"\r\n")
    fields = first.split(b" ")
    if (len(fields) != 3 or fields[0] != b"GET"
            or fields[2] not in (b"HTTP/1.0", b"HTTP/1.1")):
        return b""
    target = fields[1]
    if (not target.startswith(b"http://") or len(target) == 7 or target[7] in b"/?#"
            or len(target) > 4096 or not all(33 <= c <= 126 for c in target)):
        return b""
    for header in headers:
        key, sep, value = header.partition(b":")
        if (not sep or not key.replace(b"-", b"").isalnum()
                or key.lower() in (b"transfer-encoding", b"content-length", b"expect", b"upgrade")
                or any(c < 32 and c != 9 or c == 127 for c in value)):
            return b""
    return target


class Proxy:
    # No bind or outgoing connect on the host. The untrusted client only
    # interacts with a single-use HTTP connection in its own network namespace.
    def __init__(self, listener):
        self.listener = listener
        self.listener.setblocking(False)
        self.remaining = 8
        self.waiting = False
        self.client = None
        self.response = None

    def close(self):
        if self.client is not None:
            self.client.close()
            self.client = None
        self.response = None

    def register(self, poll):
        if self.client is None:
            if self.remaining:
                poll.register(self.listener, select.POLLIN)
        elif not self.waiting:
            poll.register(self.client, select.POLLOUT if self.response else select.POLLIN)

    def step(self, ready):
        if self.client is None:
            if self.remaining and self.listener.fileno() in ready:
                try:
                    self.client, _ = self.listener.accept()
                except BlockingIOError:
                    return
                self.client.setblocking(False)
                self.remaining -= 1
                if not self.remaining:
                    self.listener.close()
                self.deadline = time.monotonic() + 5
                self.data = bytearray()
            return
        if self.waiting:
            return
        if time.monotonic() >= self.deadline:
            if self.response:
                return self.close()
            return self.submit(b"")
        if self.client.fileno() not in ready:
            return
        try:
            if self.response:
                sent = self.client.send(self.response)
                self.response = self.response[sent:]
                if not self.response:
                    self.close()
                return
            block = self.client.recv(self.read_size())
        except BlockingIOError:
            return
        except ConnectionError:
            if self.response:
                return self.close()
            block = b""
        self.consume(block)

    def read_size(self):
        return 16385 - len(self.data)

    def consume(self, block):
        self.data.extend(block)
        if not block or len(self.data) > 16384 or b"\r\n\r\n" in self.data:
            self.submit(get_target(self.data))

    def submit(self, target):
        self.waiting = True
        self.data = bytearray()
        sys.stdout.buffer.write(b"IP1" + struct.pack("<H", len(target)) + target)
        sys.stdout.buffer.flush()

    def receive(self, chunk):
        if not self.waiting or not chunk:
            raise RuntimeError()
        self.data.extend(chunk)
        if len(self.data) < 6:
            return
        status, size = struct.unpack_from("<HI", self.data)
        if size > 1048576 or len(self.data) > size + 6 or not 200 <= status <= 599:
            raise RuntimeError()
        if len(self.data) == size + 6:
            reason = "OK" if status < 300 else "Rejected"
            head = (f"HTTP/1.1 {status} {reason}\r\nContent-Length: {size}\r\n"
                    "Connection: close\r\n\r\n").encode("ascii")
            self.response = memoryview(head + self.data[6:])
            self.waiting = False
            self.deadline = time.monotonic() + 5
