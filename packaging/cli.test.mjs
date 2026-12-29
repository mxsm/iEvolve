import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { contents, releaseClient, writeArchive } from './cli.mjs';
import { payload } from '../ievolve-app/packaging/tools.mjs';

function fixture() {
  const dir = mkdtempSync(join(tmpdir(), 'cli package '));
  const client = join(dir, 'ievolve.exe');
  const host = join(dir, 'ievolve-host.exe');
  writeFileSync(client, Buffer.concat([...payload().values()]));
  writeFileSync(host, 'companion');
  writeFileSync(join(dir, 'sample.json'), 'unrelated data');
  return { dir, client, host };
}

test('require the learning build and its companion from the same Cargo invocation', () => {
  const { client, host } = fixture();
  const cli = { executable: client, features: ['learning'] };
  const process = { executable: host, features: [] };
  assert.equal(releaseClient([cli, process]), client);
  assert.throws(() => releaseClient([cli]), /companion/);
  assert.throws(() => releaseClient([{ ...cli, features: [] }, process]), /learning/);
});

test('reject stale helpers and omit unrelated build outputs', () => {
  const { client } = fixture();
  const files = contents(client);
  assert.deepEqual([...files.keys()].sort(), [
    'INSTALL.md', 'LICENSE', 'RELEASE-NOTES.md', 'SHA256SUMS',
    'ievolve-host.exe', 'ievolve.exe', 'linux/ievolve-agent.py',
    'linux/ievolve-host.py', 'linux/ievolve-mcp.py',
  ]);
  const sums = files.get('SHA256SUMS').toString().trimEnd().split('\n');
  assert.equal(sums.length, files.size - 1);
  for (const [name, bytes] of files) {
    if (name === 'SHA256SUMS') continue;
    assert.ok(sums.includes(createHash('sha256').update(bytes).digest('hex') + '  ' + name));
  }
  writeFileSync(client, 'different binary');
  assert.throws(() => contents(client), /embedded helper/);
});

test('reject altered files and unexpected state before writing any ZIP', () => {
  const { client, dir } = fixture();
  const files = contents(client);
  files.set('project.db', Buffer.from('unexpected'));
  assert.throws(() => writeArchive(dir, files), /Unexpected contents/);
  files.delete('project.db');
  files.get('ievolve.exe')[0] ^= 1;
  assert.throws(() => writeArchive(dir, files), /checksum mismatch/);
});

test('protect existing outputs and verify the archive digest', () => {
  const { client, dir } = fixture();
  const files = contents(client);
  const archive = writeArchive(dir, files);
  const digest = createHash('sha256').update(readFileSync(archive)).digest('hex');
  assert.equal(readFileSync(archive + '.sha256', 'utf8').split(' ')[0], digest);
  assert.throws(() => writeArchive(dir, files), /EEXIST/);
  assert.equal(createHash('sha256').update(readFileSync(archive)).digest('hex'), digest);
});
