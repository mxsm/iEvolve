import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, unlinkSync, writeFileSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  bridges, companions, executables, payload, root, verifyBridge,
} from '../ievolve-app/packaging/tools.mjs';

/** @typedef {{executable: string | null, features: string[]}} CargoArtifact */
/** @typedef {Map<string, Buffer>} Contents */

const docs = ['INSTALL.md', 'RELEASE-NOTES.md'];
const members = [...executables, ...bridges.map(b => 'linux/' + b.name), 'LICENSE', ...docs];
const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');

/** @param {CargoArtifact[]} artifacts */
export function releaseClient(artifacts) {
  const cli = companions(artifacts.map(a => a.executable).filter(Boolean));
  if (!artifacts.some(a => a.executable === cli && a.features.includes('learning'))) {
    throw new Error('CLI artifact requires learning');
  }
  return cli;
}

/** @param {Contents} files */
function checksums(files) {
  return Buffer.from(members.map(name => sha256(files.get(name)) + '  ' + name + '\n').join(''));
}

/** @param {string} client @returns {Contents} */
export function contents(client) {
  const files = new Map();
  for (const name of executables) files.set(name, readFileSync(join(dirname(client), name)));
  for (const [name, bytes] of payload()) {
    verifyBridge(name, bytes, files.get('ievolve.exe'));
    files.set('linux/' + name, bytes);
  }
  files.set('LICENSE', readFileSync(join(root, 'LICENSE')));
  for (const name of docs) files.set(name, readFileSync(join(root, 'packaging', name)));
  files.set('SHA256SUMS', checksums(files));
  return files;
}

/** @param {string} output @param {Contents} files */
export function writeArchive(output, files, version = '0.1.0') {
  if (!/^\d+\.\d+\.\d+$/.test(version)) throw new Error('Invalid version');
  const names = [...members, 'SHA256SUMS'];
  if (files.size !== names.length || names.some(name => !files.get(name)?.length)
      || !checksums(files).equals(files.get('SHA256SUMS'))) {
    throw new Error('Unexpected contents or checksum mismatch');
  }
  const name = 'ievolve-' + version + '-windows-x86_64';
  const dir = join(output, name);
  const zip = dir + '.zip';
  if (existsSync(zip) || existsSync(zip + '.sha256')) throw new Error('EEXIST: choose a new output directory');
  mkdirSync(output, { recursive: true });
  mkdirSync(dir);
  mkdirSync(join(dir, 'linux'));
  for (const key of names) writeFileSync(join(dir, key), files.get(key), { flag: 'wx' });

  // Read the ZIP back before writing either distribution file. Explicit names
  // keep unrelated files in the build directory out of the archive.
  const tar = join(process.env.SystemRoot, 'System32', 'tar.exe');
  const options = { cwd: dir, windowsHide: true, maxBuffer: 128 * 1024 * 1024 };
  const staged = join(dir, 'archive.zip');
  execFileSync(tar, ['--format=zip', '-cf', staged, ...names], options);
  try {
    const list = execFileSync(tar, ['-tf', staged], { ...options, encoding: 'utf8' });
    const actual = list.trimEnd().split(/\r?\n/);
    if (actual.length !== names.length || actual.some((file, i) => file !== names[i])) {
      throw new Error('Unexpected ZIP members');
    }
    for (const key of names) {
      const decoded = execFileSync(tar, ['-xOf', staged, key], options);
      if (!decoded.equals(files.get(key))) throw new Error('ZIP readback failed for ' + key);
    }
    const data = readFileSync(staged);
    writeFileSync(zip, data, { flag: 'wx' });
    writeFileSync(zip + '.sha256', sha256(data) + '  ' + basename(zip) + '\n', { flag: 'wx' });
    return zip;
  } finally {
    unlinkSync(staged);
  }
}

function build(output) {
  if (process.platform !== 'win32' || process.arch !== 'x64') throw new Error('Use Windows x64');
  const result = execFileSync('cargo', [
    'build', '--release', '--locked', '--target', 'x86_64-pc-windows-msvc',
    '-p', 'ievolve-cli', '-p', 'ievolve-process', '--bins', '--features', 'ievolve-cli/learning',
    '--message-format=json-render-diagnostics',
  ], {
    cwd: root, windowsHide: true, stdio: ['ignore', 'pipe', 'inherit'],
    encoding: 'utf8', maxBuffer: 32 * 1024 * 1024,
  });
  const cli = releaseClient(result.trim().split(/\r?\n/).map(line => JSON.parse(line)));
  const version = execFileSync(cli, ['--version'], { encoding: 'utf8' }).trim();
  const match = /^ievolve (\d+\.\d+\.\d+)$/.exec(version);
  if (!match || (process.env.GITHUB_REF_TYPE === 'tag' && process.env.GITHUB_REF_NAME !== 'v' + match[1])) {
    throw new Error('Unexpected CLI version or tag');
  }
  console.log(writeArchive(output, contents(cli), match[1]));
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  build(resolve(process.argv[2] ?? join(root, 'dist')));
}
