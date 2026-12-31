"""Per-run app-server profile for the local worker."""
import hashlib
import os
import pathlib
import sys

binary = pathlib.Path(sys.argv[1], "codex")
if binary.is_symlink() or not binary.is_file():
    sys.exit(78)
with binary.open("rb") as f:
    digest = hashlib.sha256()
    for block in iter(lambda: f.read(1024 * 1024), b""):
        digest.update(block)
    if digest.hexdigest() != "3ac5e313f8700d02b43b3ed9cc29c5f3d57029f10d3d01b660b23584ba40392e":
        sys.exit(78)
home = pathlib.Path.home() / "codex"
home.mkdir(mode=0o700)
os.environ["CODEX_HOME"] = str(home)
(home / "config.toml").write_text("""
model = "gpt-5.4-mini"
model_provider = "bridge"
approval_policy = "untrusted"
sandbox_mode = "read-only"
web_search = "disabled"
check_for_update_on_startup = false
[analytics]
enabled = false
[feedback]
enabled = false
[features]
multi_agent = false
apps = false
shell_snapshot = false
shell_tool = false
unified_exec = false
[model_providers.bridge]
name = "bridge"
base_url = "{url}"
wire_api = "responses"
request_max_retries = 0
stream_max_retries = 0
supports_websockets = false
""".format(url=os.environ["IEVOLVE_MODEL_URL"]))
bridge = pathlib.Path(os.environ["TMPDIR"]) / "ievolve-mcp.py"
if bridge.is_file():
    with (home / "config.toml").open("a") as config:
        config.write("""
[mcp_servers.ievolve]
command = "/usr/bin/python3"
args = ["-I","-S","-B","{bridge}"]
required = true
""".format(bridge=bridge))
os.execv(binary, [str(binary), "app-server", "--listen", "stdio://"])
