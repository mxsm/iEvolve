"""A deterministic Pi RPC peer. Run only in the local agent bridge."""
import http.client
import json
import os
import sys
import urllib.parse

mode = sys.argv[1]
path = "test_code.py" if mode == "testonly" else "code"
assert not os.path.exists(".agents")


def emit(kind, **fields):
    print(json.dumps(dict(type=kind, **fields)), flush=True)


def confirm(key, title, detail):
    emit("extension_ui_request", method="confirm", title=title,
         message=json.dumps(detail), id=key)
    reply = json.loads(input())
    assert reply["type"] == "extension_ui_response" and reply["id"] == key
    return reply["confirmed"]


def model():
    url = urllib.parse.urlsplit(os.environ["IEVOLVE_MODEL_URL"])
    connection = http.client.HTTPConnection(url.netloc, timeout=5)
    body = json.dumps(dict(model="qwen3:1.7b", stream=True,
                           messages=[dict(role="user", content="Fix")]))
    connection.request("POST", url.path + "/chat/completions", body, {"Content-Type": "application/json"})
    response = connection.getresponse()
    assert response.status == 200 and response.read()
    connection.close()


assert confirm("init", "ievolve.ready", dict(version=1, tools=["read", "edit"]))
request = json.loads(input())
assert request["type"] == "get_state"
emit("response", command="get_state", success=True, id=request["id"], data=dict(
    model=dict(id="qwen3:1.7b", provider="ievolve", api="openai-completions",
               baseUrl=os.environ["IEVOLVE_MODEL_URL"]),
    sessionId="isolated", isStreaming=False, isCompacting=False, autoCompactionEnabled=False,
    messageCount=0, pendingMessageCount=0))
request = json.loads(input())
assert request["type"] == "prompt" and request["message"]
emit("response", command="prompt", success=True, id=request["id"], data=dict(disposition="started"))
emit("agent_start")
model()
for name, args in [("read", dict(path=path)), ("edit", dict(path=path, oldText="one", newText="two"))]:
    tool = dict(toolCallId="call-" + name, toolName=name)
    emit("tool_execution_start", **tool, args=args)
    accepted = confirm("ui-" + name, "ievolve.tool", dict(id=tool["toolCallId"], tool=name, args=args))
    if not accepted:
        assert mode == "refusal"
        sys.exit(0)
    if name == "read":
        with open(path, "rb") as file:
            original = file.read()
        assert original.count(b"one") == 1
    else:
        with open(path, "wb") as file:
            file.write(original.replace(b"one", b"tampered" if mode == "tamper" else b"two"))
        if mode == "crash":
            sys.exit(9)
    emit("tool_execution_end", **tool, isError=False)
if mode == "cancel":
    assert json.loads(input())["type"] == "abort"
    sys.exit(0)
model()
emit("agent_end", willRetry=False, messages=[
    dict(role="assistant", stopReason="stop", model="qwen3:1.7b", provider="ievolve")])
emit("agent_settled", aborted=False)
assert not sys.stdin.read()
