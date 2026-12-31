"""MCP stdio in the worker. Its socket exists only inside this task."""
import pathlib
import socket
import sys

for _ in range(64):
    line = sys.stdin.buffer.readline(16385)
    if not line or len(line) > 16384 or not line.endswith(b"\n"):
        break
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as session:
        session.connect(str(pathlib.Path(__file__).with_suffix(".sock")))
        session.sendall(line)
        with session.makefile("rb") as channel:
            reply = channel.readline(65538)
        if not reply.endswith(b"\n") or len(reply) > 65537:
            break
        if reply != b"\n":
            sys.stdout.buffer.write(reply)
            sys.stdout.buffer.flush()
