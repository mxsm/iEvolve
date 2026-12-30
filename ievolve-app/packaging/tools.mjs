import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
export const root = fileURLToPath(new URL('../../', import.meta.url));

export const executables = ['ievolve.exe', 'ievolve-host.exe'];

// Verify the actual embedded preflight. Never ship or load it as a sidecar.
export function verifyNative(client) {
  const probe = readFileSync(join(root, 'crates/sandbox/src/windows/probe.ps1'));
  if (!probe.length || !client.includes(probe)) throw new Error('Missing or stale native sandbox probe');
  if (client.includes('/usr/bin/bwrap') || client.includes('wsl.exe')) {
    throw new Error('Found a Linux command bridge in a Windows binary');
  }
}

export function companions(outputs) {
  const artifacts = outputs.map(file => resolve(file));
  const cli = artifacts.find(p => basename(p) === executables[0]);
  if (!cli || !artifacts.includes(join(dirname(cli), executables[1]))) throw new Error('Missing companion binaries');
  return cli;
}

function prepare() {
  if (process.platform !== 'win32') throw new Error('Run the Windows installer build on Windows');
  const args = ['build', '--locked', '-p', 'ievolve-cli', '-p', 'ievolve-process',
    '--bins', '--features', 'ievolve-cli/learning', '--message-format=json-render-diagnostics'];
  if (process.env.TAURI_ENV_DEBUG !== 'true') args.push('--release');
  const lines = execFileSync('cargo', args, {
    cwd: root, windowsHide: true, encoding: 'utf8', maxBuffer: 32 * 1024 * 1024,
    stdio: ['ignore', 'pipe', 'inherit'],
  }).trim().split(/\r?\n/);
  const outputs = lines.map(line => JSON.parse(line).executable).filter(Boolean);
  const cli = companions(outputs);
  verifyNative(readFileSync(cli));
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) prepare();

// Tauri stamps the bundle type while packing, then restores the build output.
// Require the entire installed image to match the expected NSIS image.
export function nsisImage(original) {
  const marker = '__TAURI_BUNDLE_TYPE_VAR_UNK';
  const index = original.indexOf(marker);
  if (index < 0 || original.indexOf(marker, index + 1) !== -1) throw new Error('Ambiguous Tauri bundle type');
  const image = Buffer.from(original);
  image.write('__TAURI_BUNDLE_TYPE_VAR_NSS', index);
  return image;
}
