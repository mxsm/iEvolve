// Run from the workspace root. Build a unique application so the smoke test
// cannot select an existing installation, profile or single-instance mutex.
import assert from 'node:assert/strict';
import { generateTestIdentity, signChannel } from './channel.mjs';
import { copyFileSync } from 'node:fs';
import { execFileSync, spawnSync } from 'node:child_process';
import { randomBytes, createHash } from 'node:crypto';
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve, isAbsolute } from 'node:path';
import { executables, root, verifyNative, nsisImage } from './tools.mjs';

assert.equal(process.platform, 'win32');
assert.equal(process.arch, 'x64');
const ui = join(root, 'ievolve-app/ui');
const nonce = randomBytes(12).toString('hex');
const identifier = 'io.github.mxsm.ievolve.check' + nonce;
const productName = 'iEvolveCheck' + nonce;
const test = mkdtempSync(join(tmpdir(), 'ievolve-install-'));
const folder = join(test, 'installed');
const home = join(test, 'data');
const config = join(test, 'bundle.json');
const hash = file => createHash('sha256').update(readFileSync(file)).digest('hex');
const node = process.execPath;
const signed = process.argv.includes('--signed');
const signing = join(test, 'signed');
const build = { ...process.env };
for (const key of ['IEVOLVE_UPDATE_PUBLIC_KEY', 'TAURI_SIGNING_PRIVATE_KEY', 'TAURI_SIGNING_PRIVATE_KEY_PATH', 'TAURI_SIGNING_PRIVATE_KEY_PASSWORD']) {
  delete build[key];
}
const quiet = { cwd: root, windowsHide: true, env: build };
const env = { ...process.env, IEVOLVE_HOME: home, IEVOLVE_TEST_INSTALL: folder,
  IEVOLVE_TEST_IDENTIFIER: identifier };
const data = join(home, 'keep.txt');
const marker = join(folder, 'ievolve.install');
const uninstaller = join(folder, 'uninstall.exe');

function run(exe, args) {
  const result = spawnSync(exe, args, { cwd: test, env, windowsHide: true,
    windowsVerbatimArguments: true, timeout: 120000 });
  if (result.error) throw result.error;
  assert.equal(result.signal, null);
  return result.status;
}

function owned() {
  return existsSync(marker) && !lstatSync(folder).isSymbolicLink()
    && realpathSync(folder) === join(realpathSync(test), 'installed')
    && readFileSync(marker, 'utf8') === identifier;
}

function exercise() {
  if (signed) {
    if (process.env.IEVOLVE_UPDATE_TEST_TARGET) {
      assert.ok(isAbsolute(process.env.IEVOLVE_UPDATE_TEST_TARGET), 'Use an absolute test build directory');
    }
    mkdirSync(signing);
    build.IEVOLVE_UPDATE_PUBLIC_KEY = generateTestIdentity(signing,build);
  }
  const target = JSON.parse(execFileSync('cargo', ['metadata','--no-deps','--locked','--format-version','1'], quiet)).target_directory;
  const release = join(target, 'release');
  const base = JSON.parse(readFileSync(join(root, 'ievolve-app/tauri.conf.json')));
  writeFileSync(config, JSON.stringify({ productName, identifier, bundle: { publisher: productName } }));
  const npm = process.env.npm_execpath;
  assert.ok(npm, 'Run npm --prefix ievolve-app/ui run test:installer');
  execFileSync(node, [npm, '--prefix', 'ievolve-app/ui', 'exec', '--', 'tauri', 'build', '--config', config, '--', '--locked'],
    { ...quiet, stdio: 'inherit' });
  const installer = join(release,'bundle/nsis',productName + '_' + base.version + '_x64-setup.exe');
  const script = readFileSync(join(release,'nsis/x64/installer.nsi'),'utf8').replaceAll('\0','');
  for (const [name, value] of Object.entries({ PRODUCTNAME: productName, MANUFACTURER: productName,
    BUNDLEID: identifier, INSTALLMODE: 'currentUser' })) {
    assert.ok(script.includes('!define ' + name + ' "' + value + '"'), 'Unexpected ' + name);
  }
  console.log('Verified the isolated user installer and its application ID');
  mkdirSync(home);
  writeFileSync(data, 'retain');
  const occupied = join(test, 'occupied');
  mkdirSync(occupied);
  const unrelated = join(occupied, 'ievolve.exe');
  writeFileSync(unrelated, 'unrelated');
  assert.notEqual(run(installer, ['/S','/NS','/D=' + occupied]), 0);
  assert.equal(readFileSync(unrelated,'utf8'), 'unrelated');
  assert.ok(!existsSync(join(occupied,'uninstall.exe')));
  console.log('Refused an occupied destination without replacing its command');
  assert.equal(run(installer, ['/S','/NS','/D=' + folder]), 0);
  assert.ok(owned());
  for (const file of [...executables,'ievolve-app.exe']) {
    const source = readFileSync(join(release, file));
    const expected = file === 'ievolve-app.exe' ? nsisImage(source) : source;
    assert.equal(hash(join(folder, file)), createHash('sha256').update(expected).digest('hex'), file);
  }
  assert.equal(hash(join(folder,'LICENSE')), hash(join(root,'LICENSE')));
  assert.equal(existsSync(join(folder, 'linux')), false);
  for (const client of ['ievolve.exe', 'ievolve-app.exe']) {
    verifyNative(readFileSync(join(folder, client)));
  }
  const cli = join(folder,'ievolve.exe');
  const command = { cwd: test, env, windowsHide: true, encoding: 'utf8' };
  assert.equal(execFileSync(cli, ['--version'],command).trim(), 'ievolve ' + base.version);
  execFileSync(cli, ['preflight','--json'],command);
  console.log('Verified installed binaries, license and local command runner. The installed CLI completed preflight.');
  execFileSync(node,[npm, '--prefix', ui, 'run', 'test:packaged'],{cwd:test,env,stdio:'inherit',windowsHide:true});
  if (signed) {
    // Build a second version under this same test identity. Neither artifact is distributable.
    const [major,minor,patch] = base.version.split('.');
    const version = [major,minor,Number(patch)+1].join('.');
    writeFileSync(config, JSON.stringify({productName,identifier,version,bundle:{publisher:productName}}));
    execFileSync(node,[npm,'--prefix','ievolve-app/ui','exec','--','tauri','build','--config',config,'--','--locked'],
      {...quiet,stdio:'inherit'});
    const image = join(signing,'ievolve-setup.exe');
    copyFileSync(join(release,'bundle/nsis',productName+'_'+version+'_x64-setup.exe'),image);
    execFileSync('pwsh.exe',['-NoProfile','-NonInteractive','-File',join(root,'ievolve-app/packaging/test-certificate.ps1'),image],
      {...quiet,stdio:'inherit'});
    signChannel(signing,version,build);
    rmSync(join(signing,'update'));
    const check = {...build,IEVOLVE_UPDATE_TEST:test};
    if (process.env.IEVOLVE_UPDATE_TEST_TARGET) check.CARGO_TARGET_DIR = process.env.IEVOLVE_UPDATE_TEST_TARGET;
    delete check.IEVOLVE_UPDATE_PUBLIC_KEY;
    execFileSync('cargo',['test','--locked','--offline','-p','ievolve-app','--features','learning','--bin','ievolve-app',
      'updates::tests::signed_installation_and_recovery','--','--ignored','--exact','--nocapture'],{...quiet,env:check,stdio:'inherit'});
    assert.ok(owned());
    assert.equal(hash(join(folder,'ievolve-app.exe')),createHash('sha256').update(nsisImage(readFileSync(join(release,'ievolve-app.exe')))).digest('hex'));
    console.log('Rejected altered signatures, preserved the working installation after failure and installed the signed test version.');
  }
}

try {
  exercise();
} finally {
  if (owned()) {
    assert.ok(existsSync(uninstaller) && !lstatSync(uninstaller).isSymbolicLink());
    const foreign = join(folder,'user-note.txt');
    writeFileSync(foreign, 'retain', { flag: 'wx' });
    // A filename used by an old release is not proof that this build owns it.
    const legacy = join(folder, 'linux', 'ievolve-host.py');
    mkdirSync(dirname(legacy), { recursive: true });
    writeFileSync(legacy, 'unrelated', { flag: 'wx' });
    // Keep the uninstaller in place so the child exit code is authoritative.
    assert.equal(run(uninstaller, ['/S','_?=' + folder]), 0);
    for (const file of [...executables,'ievolve-app.exe','LICENSE','ievolve.install']) {
      assert.ok(!existsSync(join(folder,file)), 'Left installed file ' + file);
    }
    assert.equal(readFileSync(data,'utf8'),'retain');
    assert.equal(readFileSync(foreign,'utf8'),'retain');
    assert.equal(readFileSync(legacy, 'utf8'), 'unrelated');
    console.log('Uninstalled only the isolated build. Both shared data and unrelated files survived.');
  }
  assert.equal(dirname(resolve(test)), resolve(tmpdir()));
  assert.equal(dirname(realpathSync(test)), realpathSync(tmpdir()));
  assert.ok(!existsSync(marker) && !existsSync(join(folder, 'ievolve-app.exe')));
  rmSync(test, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
}
