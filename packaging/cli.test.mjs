import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { contents, releaseClient, writeArchive } from './cli.mjs';
import { root } from '../ievolve-app/packaging/tools.mjs';

function fixture(t) {
  const dir = mkdtempSync(join(tmpdir(), 'cli package '));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const client = join(dir, 'ievolve.exe');
  const host = join(dir, 'ievolve-host.exe');
  writeFileSync(client, readFileSync(join(root, 'crates/sandbox/src/windows/probe.ps1')));
  writeFileSync(host, 'companion');
  writeFileSync(join(dir, 'sample.json'), 'unrelated data');
  return { dir, client, host };
}

test('require the learning build and its companion from the same Cargo invocation', t => {
  const { client, host } = fixture(t);
  const cli = { executable: client, features: ['learning'] };
  const process = { executable: host, features: [] };
  assert.equal(releaseClient([cli, process]), client);
  const mixed = { ...cli, executable: client.replace('\\', '/') };
  assert.equal(releaseClient([{ executable: null }, mixed, process]), client);
  assert.throws(() => releaseClient([
    { ...mixed, features: [] }, { ...process, features: ['learning'] },
  ]), /learning/);
  assert.throws(() => releaseClient([cli]), /companion/);
  assert.throws(() => releaseClient([{ ...cli, features: [] }, process]), /learning/);
});

test('reject stale native probes and omit unrelated build outputs', t => {
  const { client } = fixture(t);
  const files = contents(client);
  assert.deepEqual([...files.keys()].sort(), [
    'INSTALL.md', 'LICENSE', 'RELEASE-NOTES.md', 'SHA256SUMS',
    'ievolve-host.exe', 'ievolve.exe',
  ]);
  const sums = files.get('SHA256SUMS').toString().trimEnd().split('\n');
  assert.equal(sums.length, files.size - 1);
  for (const [name, bytes] of files) {
    if (name === 'SHA256SUMS') continue;
    assert.ok(sums.includes(createHash('sha256').update(bytes).digest('hex') + '  ' + name));
  }
  writeFileSync(client, 'different binary');
  assert.throws(() => contents(client), /native sandbox probe/);
});

test('reject altered files and unexpected state before writing any ZIP', t => {
  const { client, dir } = fixture(t);
  const files = contents(client);
  files.set('project.db', Buffer.from('unexpected'));
  assert.throws(() => writeArchive(dir, files), /Unexpected contents/);
  files.delete('project.db');
  files.get('ievolve.exe')[0] ^= 1;
  assert.throws(() => writeArchive(dir, files), /checksum mismatch/);
});

test('protect existing outputs and verify the archive digest', t => {
  const { client, dir } = fixture(t);
  const files = contents(client);
  const archive = writeArchive(dir, files);
  const digest = createHash('sha256').update(readFileSync(archive)).digest('hex');
  assert.equal(readFileSync(archive + '.sha256', 'utf8').split(' ')[0], digest);
  assert.throws(() => writeArchive(dir, files), /EEXIST/);
  assert.equal(createHash('sha256').update(readFileSync(archive)).digest('hex'), digest);
});

function checkInstructions(dir) {
  const guide = readFileSync(join(root, 'packaging/INSTALL.md'), 'utf8');
  const block = guide.match(/```powershell\r?\n([\s\S]*?)\r?\n```/);
  assert.ok(block, 'The archive verification block is missing');
  const home = join(process.env.SystemRoot, 'System32/WindowsPowerShell/v1.0');
  const shell = join(home, 'powershell.exe');
  const script = '[Console]::OutputEncoding = [Text.UTF8Encoding]::new()\n' +
    block[1] + '\n[Console]::Write($cli)';
  const result = spawnSync(shell, ['-NoProfile', '-NonInteractive', '-Command', script], {
    // Do not import PowerShell 7 modules from the test runner.
    env: { ...process.env, PSModulePath: join(home, 'Modules') },
    cwd: dir, encoding: 'utf8', windowsHide: true, timeout: 30_000,
  });
  assert.ifError(result.error);
  return result;
}

test('the shipped PowerShell instructions return only a verified client path', t => {
  const { client, dir } = fixture(t);
  const archive = writeArchive(dir, contents(client));
  const digest = readFileSync(archive + '.sha256');
  writeFileSync(archive + '.sha256', 'wrong');
  const bad = checkInstructions(dir);
  assert.notEqual(bad.status, 0);
  assert.match(bad.stderr, /Archive checksum mismatch/);
  writeFileSync(archive + '.sha256', digest);
  const result = checkInstructions(dir);
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, join(dir, 'ievolve-cli', 'ievolve.exe'));
  assert.match(checkInstructions(dir).stderr, /Choose a new destination/);
});

test('the installation guide rejects unexpected files and damaged manifests', t => {
  for (const [name, modify, message] of [
    ['extra', files => files.set('extra.txt', 'unexpected'), /Unexpected archive contents/],
    ['omitted', files => files.delete('ievolve-host.exe'), /Unexpected archive contents/],
    ['substituted', files => {
      files.delete('ievolve-host.exe');
      files.set('helper.exe', 'unexpected');
    }, /Unexpected archive contents/],
    ['changed', files => files.set('ievolve-host.exe', 'changed'), /Invalid checksum entry/],
    ['missing', (_, lines) => lines.pop(), /Incomplete manifest/],
    ['duplicate', (_, lines) => { lines[1] = lines[0]; }, /Invalid checksum entry/],
    ['path', (_, lines) => { lines[0] = lines[0].replace('ievolve.exe', '../ievolve.exe'); }, /Invalid checksum entry/],
  ]) {
    const { client, dir } = fixture(t);
    const files = contents(client);
    const lines = files.get('SHA256SUMS').toString().trimEnd().split('\n');
    modify(files, lines);
    files.set('SHA256SUMS', lines.join('\n') + '\n');
    // Give the altered ZIP a matching outer digest to exercise the inner checks.
    for (const [key, value] of files) writeFileSync(join(dir, key), value);
    const zip = 'ievolve-0.1.0-windows-x86_64.zip';
    const tar = join(process.env.SystemRoot, 'System32', 'tar.exe');
    execFileSync(tar, ['--format=zip', '-cf', zip, ...files.keys()], { cwd: dir, windowsHide: true });
    const digest = createHash('sha256').update(readFileSync(join(dir, zip))).digest('hex');
    writeFileSync(join(dir, zip + '.sha256'), digest + '  ' + zip + '\n');
    const result = checkInstructions(dir);
    assert.notEqual(result.status, 0, name);
    assert.equal(result.stdout, '', name);
    assert.match(result.stderr, message, name);
  }
});
