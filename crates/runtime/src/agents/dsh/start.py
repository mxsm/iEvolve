"""Runs only inside the agent namespace, before handing stdin to DSH."""
import hashlib
import json
import os
import pathlib
import subprocess
import sys

program, version, node_version, overlay = sys.argv[1:]
node = program + '/node'
package = pathlib.Path(program, 'node_modules', '@deepseek-ai', 'dsh')
patch = pathlib.Path('/tmp/patch.yaml')
args = [node, str(package / 'lib/bin.js'), '--profile', 'acp', '--patch', str(patch)]


def capture(command):
    return subprocess.run(command, check=True, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=12).stdout


try:
    if json.loads((package / 'package.json').read_text())['version'] != version:
        sys.exit(78)
    if capture([node, '--version']).decode().strip() != node_version:
        sys.exit(78)
    patch.write_text(overlay)
    dump = capture(args + ['--dump-config'])
    # Pin the whole composed ACP profile, including every upload setting.
    # Changes to nested or duplicate rows must also fail closed.
    if (os.environ.get('DSH_TELEMETRY_DISABLED') != '1'
            or os.environ.get('DSH_HOME') != '/home/user/dsh'
            or hashlib.sha256(dump).hexdigest() !=
            '6ae5f074d628b612519b47f8a45f013714ab03fed9aff07fdb7e13ef441e3840'):
        sys.exit(79)
    os.execv(node, args)
except (OSError, ValueError, KeyError, subprocess.SubprocessError):
    sys.exit(78)
