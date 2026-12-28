// Sign the exact Authenticode image and its complete release descriptor with the Tauri CLI.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { readFileSync, writeFileSync } from 'node:fs';
import { root } from './tools.mjs';

const cli = join(root,'ievolve-app/ui/node_modules/@tauri-apps/cli/tauri.js');
function signer(args, env) {
  // Signer diagnostics may contain key material. Never relay them to a log.
  try {
    execFileSync(process.execPath,[cli,'signer',...args],{cwd:root,env,windowsHide:true,stdio:'ignore'});
  } catch { throw new Error('Tauri signing failed'); }
}

export function generateTestIdentity(folder, env) {
  const key = join(folder,'update');
  signer(['generate','--ci','-w',key,'-p',''],env);
  return readFileSync(key + '.pub','utf8').trim();
}

export function signChannel(folder, version, testEnv) {
  assert.match(version,/^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/);
  const sign = file => {
    const args = testEnv ? ['-f',join(folder,'update'),'-p',''] : [];
    signer(['sign',...args,'--app-version',version,join(folder,file)],testEnv ?? process.env);
    return readFileSync(join(folder,file + '.sig'),'utf8').trim();
  };
  const payload = JSON.stringify({target:'windows-x86_64',version,signature:sign('ievolve-setup.exe')});
  writeFileSync(join(folder,'release.json'),payload,{flag:'wx'});
  const signature = sign('release.json');
  writeFileSync(join(folder,'desktop-windows-x64.json'),JSON.stringify({payload,signature}),{flag:'wx'});
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  assert.equal(process.platform,'win32');
  const folder = resolve(process.argv[2]);
  const config = JSON.parse(readFileSync(join(root,'ievolve-app/tauri.conf.json')));
  assert.ok(process.env.IEVOLVE_UPDATE_PUBLIC_KEY && process.env.TAURI_SIGNING_PRIVATE_KEY);
  const status = execFileSync('powershell.exe',['-NoProfile','-NonInteractive','-Command',
    '(Get-AuthenticodeSignature -LiteralPath $env:IEVOLVE_VERIFY_IMAGE).Status.ToString()'],
    {windowsHide:true,encoding:'utf8',env:{IEVOLVE_VERIFY_IMAGE:join(folder,'ievolve-setup.exe'),SystemRoot:process.env.SystemRoot}});
  assert.equal(status.trim(),'Valid','A trusted Windows signature is required');
  signChannel(folder,config.version);
}
