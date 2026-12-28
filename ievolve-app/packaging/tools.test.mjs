import { strict as assert } from 'node:assert';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';
import { root, bridges, executables, payload, verifyBridge, companions, nsisImage } from './tools.mjs';

test('an installed desktop image must match every byte including the NSIS marker', () => {
  const input = Buffer.from('before__TAURI_BUNDLE_TYPE_VAR_UNKafter');
  assert.equal(nsisImage(input).toString(), 'before__TAURI_BUNDLE_TYPE_VAR_NSSafter');
  assert.throws(() => nsisImage(Buffer.concat([input, input])));
  assert.throws(() => nsisImage(Buffer.from('unmarked')));
});

test('the CLI and host use one output directory with normalized separators', () => {
  const cli = join(root, 'target/release/ievolve.exe');
  const host = join(root, 'target/release/ievolve-host.exe');
  assert.equal(companions([cli, host.replaceAll('\\', '/')]), cli);
  assert.throws(() => companions([cli, join(root, 'elsewhere/ievolve-host.exe')]));
});

test('missing or stale Linux code cannot be bundled', () => {
  assert.throws(() => verifyBridge('helper', Buffer.alloc(0), Buffer.alloc(0)));
  assert.throws(() => verifyBridge('helper', Buffer.from('new'), Buffer.from('old')));
});

test('package only the Linux bridges that are also compiled into the clients', () => {
  const sources = payload();
  assert.deepEqual([...sources.keys()], ['ievolve-host.py', 'ievolve-agent.py', 'ievolve-mcp.py']);
  for (const bridge of bridges) {
    const bytes = bridge.parts.map(p => readFileSync(join(root, 'crates/sandbox/src', p + '.py'), 'utf8')).join('\n');
    assert.equal(sources.get(bridge.name).toString(), bytes);
  }
});

test('the installer cannot require elevation, replace an unrelated install or remove the shared profile', () => {
  const config = JSON.parse(readFileSync(join(root, 'ievolve-app/tauri.conf.json')));
  const nsis = config.bundle.windows.nsis;
  assert.equal(nsis.installMode, 'currentUser');
  assert.equal(config.bundle.windows.webviewInstallMode.type, 'skip');
  assert.ok(config.build.features.includes('learning'));
  assert.ok(config.build.beforeBundleCommand.script.includes('tools.mjs'));
  const hooks = readFileSync(join(root, 'ievolve-app', nsis.installerHooks), 'utf8');
  assert.doesNotMatch(hooks, /\$PROFILE|IEVOLVE_HOME|\.ievolve[\\"]|HKLM|RMDir\s+\/r|taskkill|ExecShell/i);
  assert.match(hooks, /NSIS_HOOK_PREINSTALL[\s\S]*?Abort/);
  assert.match(hooks, /NSIS_HOOK_PREUNINSTALL[\s\S]*?Abort/);
  for (const file of [...executables, ...bridges.map(b => b.name), 'LICENSE']) {
    const lines = hooks.split(/\r?\n/).filter(l => l.includes(file + '"'));
    assert.ok(lines.some(line => line.trim().startsWith('File ')), file);
    assert.ok(lines.some(line => line.trim().startsWith('Delete ')), file);
  }
});
