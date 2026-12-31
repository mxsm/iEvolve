"""Verify the local DSH profile before handing it stdin."""
import hashlib
import json
import os
import pathlib
import subprocess
import sys

program, version, node_version, overlay = sys.argv[1:]
node = program + '/node'
package = pathlib.Path(program, 'node_modules', '@deepseek-ai', 'dsh')
patch = pathlib.Path(os.environ["TMPDIR"]) / "patch.yaml"
home = str(pathlib.Path.home() / "dsh")
os.environ["DSH_HOME"] = home
url = os.environ["IEVOLVE_MODEL_URL"]
args = [node, str(package / 'lib/bin.js'), '--profile', 'acp', '--patch', str(patch)]


def capture(command):
    return subprocess.run(command, check=True, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=12).stdout


def without_record_evidence(dump):
    # The only permitted delta from the pinned MCP profile is a single list
    # item, with the same separator as its neighbours. Hash every other byte.
    head, added, tail = dump.partition(b'mcp__ievolve__record_evidence')
    _, previous, separator = head.rpartition(b'mcp__ievolve__submit_evidence')
    if not (previous and added and separator
            and tail.startswith(separator + b'mcp__ievolve__request_approval')):
        sys.exit(79)
    return head + tail[len(separator):]


try:
    if json.loads((package / 'package.json').read_text())['version'] != version:
        sys.exit(78)
    if capture([node, '--version']).decode().strip() != node_version:
        sys.exit(78)
    if (pathlib.Path(program) / '.credentials.yaml').exists():
        sys.exit(78)
    cloud = os.environ.get('IEVOLVE_DSH_ROUTE') == 'account'
    expected = ('44e4017c8d227a9ed0495bef20ef9b0ee296cdd04fc737d361b1c9c3c85f1b30'
                if cloud else '6ae5f074d628b612519b47f8a45f013714ab03fed9aff07fdb7e13ef441e3840')
    if cloud:
        overlay = overlay.replace('qwen3:1.7b', 'deepseek-flash')
    evidence = os.environ.pop('IEVOLVE_DSH_RECORD_EVIDENCE', None) == '1'
    if patch.with_name('ievolve-mcp.py').is_file():
        rows = json.loads(overlay)
        registry = next(row for row in rows if row['id'] == 'tool-registry-native')
        registry['config']['allow'].extend([
            'mcp__ievolve__search_memory',
            'mcp__ievolve__submit_evidence',
            'mcp__ievolve__request_approval',
        ])
        if evidence:
            registry['config']['allow'].insert(-1, 'mcp__ievolve__record_evidence')
        overlay = json.dumps(rows)
        expected = ('2b5930f4b8ca2aef74261536ac4d2dd9e1a80fa4b5a509d047b490a72dfb7a98'
                    if cloud else 'c56e381a43c3e48b812b9eec072604808010284f839bd14b43d4400ee14d4dc9')
    elif evidence:
        sys.exit(79)
    patch.write_text(overlay.replace("http://127.0.0.1:8080/v1", url))
    dump = capture(args + ['--dump-config'])
    dump = dump.replace(url.encode(), b'http://127.0.0.1:8080/v1').replace(home.encode(), b'/home/user/dsh')
    if evidence:
        dump = without_record_evidence(dump)
    # Pin the whole composed ACP profile, including every upload setting.
    # Changes to nested or duplicate rows must also fail closed.
    if (os.environ.get('DSH_TELEMETRY_DISABLED') != '1'
            or os.environ.get('DSH_HOME') != home
            or hashlib.sha256(dump).hexdigest() != expected):
        sys.exit(79)
    os.execv(node, args)
except (OSError, ValueError, KeyError, subprocess.SubprocessError):
    sys.exit(78)
