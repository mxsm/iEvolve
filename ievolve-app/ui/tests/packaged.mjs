// A side-by-side test requires a build with its own Tauri identifier and executable name.
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import { access, mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright-core';
import { checkLanguage, checkView } from './language.mjs';
import { measure } from './performance.mjs';
import { errors } from './scenes.mjs';

const app = process.env.IEVOLVE_ISOLATED_BUILD === '1' ? 'ievolve-verification' : 'ievolve-app';
const exe = fileURLToPath(new URL(`../../../target/release/${app}.exe`, import.meta.url));
const grants = {
  main: [
    'load_view', 'act', 'follow_session', 'approve',
    'ui_ready', 'show_approval', 'plugin:window|close', 'plugin:window|minimize',
    'plugin:window|is_maximized', 'plugin:window|start_dragging',
    'plugin:window|toggle_maximize', 'plugin:window|internal_toggle_maximize',
  ],
  splash: ['show_splash', 'splash_finished'],
  tray: ['show_main', 'show_approval', 'dismiss', 'quit', 'load_view', 'approve'],
  approval: ['show_main', 'dismiss', 'plugin:window|start_dragging', 'load_view', 'approve'],
};
const commands = [...new Set(Object.values(grants).flat()),
  'plugin:window|set_title', 'plugin:window|show', 'plugin:webview|create_webview_window'];
const hostile = '<script>alert(1)</script><form><button>测试按钮</button></form>';

// Each route must display its own content. Hash changes alone do not prove the
// page or its dynamically loaded modules and data reached the screen.
const screens = [
  ['/', '今天想做什么？', 'What would you like to do today?'],
  ['/?scene=confirm', '发送前确认', 'Review before sending'],
  ['/session/order', /正在跑/, /Running/],
  ['/session/order?scene=long', /条消息，核对订单字段和兼容性测试/, /Check order fields and compatibility tests/],
  ['/session/order?scene=large', /validate_discount/, /validate_discount/],
  ['/session/tokio', '程序核对的事实', 'Verified facts'],
  ['/session/export', /静态预览/, /Static preview/],
  ['/session/pay', 'DSH 断了，手上的改动还在', 'DSH disconnected. Edits are safe.'],
  ['/session/flag', '断在一条命令上，要你看一眼', 'Check one interrupted command'],
  ['/session/cent', /已经做完/, /Completed · All 3 checks passed/],
  ['/session/login', /已经做完/, /Completed · All 3 checks passed/],
  ['/monitor', /件等你决定/, /awaiting a decision/],
  ['/monitor/delivery', '未对应完成标准的改动', 'Change outside the acceptance criteria'],
  ['/monitor/compare', '对账提速到 1 分钟内', 'Reconcile orders in under a minute'],
  ['/manage/memory', /昨晚整理出/, /suggestions from last night/],
  ['/manage/packs', '能力包', 'Capability packs'],
  ['/manage/executors', /家能用/, /ready, .* to connect/],
  ['/manage/mcp', /仓库带了/, 'One repository service needs approval'],
  ['/manage/skills', /个技能，开工时只带目录/, /skills · Index only at startup/],
  ['/manage/access', /代码会发给/, /providers can receive code/],
  ['/manage/memory?scene=empty', '这个项目还没有记忆', 'No memories for this project yet'],
  ['/manage/packs?scene=empty', '还没有能力包', 'No capability packs yet'],
  ['/manage/executors?scene=empty', '还没有执行器', 'No executors yet'],
  ['/manage/mcp?scene=empty', '还没有 MCP 服务', 'No MCP services yet'],
  ['/manage/skills?scene=empty', '还没有技能', 'No skills yet'],
  ['/manage/access?scene=empty', '还没有外发记录', 'No outbound requests yet'],
  ['/settings/general', '常用', 'General'],
  ['/settings/model', /现在用/, /Using /],
  ['/settings/project', '这个项目', 'Project'],
  ['/settings/learning', '学习和记忆', 'Learning & memory'],
  ['/settings/appearance', '外观和通知', 'Appearance & alerts'],
  ['/settings/data', '数据和更新', 'Data & updates'],
  ['/setup', '该拦的都拦住了', 'All sandbox checks passed'],
  ['/setup?scene=sandbox', '沙箱还用不了，先别让它跑命令', 'Sandbox unavailable. Do not run commands.'],
  ['/?scene=failed', /加载失败/, /Couldn’t load projects/],
  ['/?scene=empty', '还没有项目', 'No projects yet'],
  ['/?scene=slow', '今天想做什么？', 'What would you like to do today?'],
];

function powershell(script, extra = {}) {
  return execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script], {
    encoding: 'utf8', windowsHide: true, env: { ...process.env, ...extra },
  }).trim();
}

async function connect(child, profile) {
  // WebView2 chooses a free loopback port and writes the debugger URL into
  // this fresh profile. Never attach to a browser on a predetermined port.
  const file = join(profile, 'EBWebView', 'DevToolsActivePort');
  for (let i = 0; i < 250; i++) {
    assert.equal(child.exitCode, null, 'The test app exited before WebView2 was ready');
    const endpoint = await readFile(file, 'utf8').catch(() => '');
    const [port, path] = endpoint.trim().split(/\r?\n/);
    if (/^\d+$/.test(port) && /^\/devtools\/browser\/[\w-]+$/.test(path)) {
      return chromium.connectOverCDP('ws://127.0.0.1:' + port + path, { timeout: 5000 });
    }
    await delay(35);
  }
  throw new Error('WebView2 did not publish a debugging endpoint in the temporary profile');
}

async function findWindow(context, label) {
  const path = label === 'main' ? '/' : '/' + label + '.html';
  for (let i = 0; i < 250; i++) {
    const page = context.pages().find(p => {
      const url = new URL(p.url());
      return url.origin === 'http://tauri.localhost' && url.pathname === path;
    });
    if (page) return page;
    await delay(20);
  }
  throw new Error('Missing packaged window: ' + label);
}

async function checkPermissions(page, label) {
  const denied = commands.filter(name => !grants[label].includes(name));
  const results = await page.evaluate(async names => {
    const ipc = window.__TAURI_INTERNALS__;
    if (!ipc?.invoke) throw new Error('Not a Tauri webview');
    return Promise.all(names.map(async name => {
      try {
        await ipc.invoke(name);
        return 'allowed';
      } catch (error) {
        return String(error);
      }
    }));
  }, denied);
  results.forEach((message, i) => assert.match(message, /not allowed/i, label + ' ' + denied[i] + ' ' + message));
  console.log(label, 'rejected', denied.join(', '));
  if (label === 'tray' || label === 'approval') {
    const result = await page.evaluate(async () => {
      const { invoke } = window.__TAURI_INTERNALS__;
      const request = await invoke('load_view', { request: { view: 'approval' } });
      const catalog = await invoke('load_view', { request: { view: 'projects' }, label: 'main' })
        .then(() => 'allowed', error => error.code);
      const reply = await invoke('approve', {
        answer: { id: 'missing', request: 'expired', digest: 'wrong', allow: true },
      });
      return { request, catalog, reply };
    });
    assert.equal(result.catalog, 'main_window_required');
    assert.deepEqual(result.request, { seq: 0, data: null });
    assert.deepEqual(result.reply, { kind: 'stale' });
  }
}

async function checkLiteral(page, selector, expected) {
  const target = page.locator(selector).filter({ hasText: expected });
  await target.waitFor();
  assert.ok((await target.innerText()).includes(expected), selector + ' stripped markup');
  assert.equal(await target.locator('form, button, script').count(), 0, selector + ' created active elements');
}

async function checkPages(page, locale) {
  const english = locale === 'en';
  const go = async hash => {
    await page.evaluate(hash => { location.hash = hash; }, hash);
    if (hash.startsWith('/session/')) {
      const path = hash.split('?')[0];
      await page.locator('.sidebar a[aria-current="page"][href="#' + path + '"]').waitFor();
      await page.locator('.session-tools .bars').waitFor();
    }
  };
  for (const [route, zh, en] of screens) {
    const expected = english ? en : zh;
    await go(route);
    await page.locator('main').getByText(expected, { exact: true }).first().waitFor();
    if (route === '/') {
      await page.locator('.home').getByRole('heading', { name: expected }).waitFor();
      await page.locator('.home textarea').and(page.getByRole('textbox', { name: english ? 'Task description' : '任务描述' })).waitFor();
    }
    await page.locator('.titlebar').getByText(english ? 'Sample data' : '示例数据', { exact: true }).waitFor();
  }
  for (const [scene, path] of Object.entries(errors)) {
    await go(path + '?scene=' + scene);
    await page.locator('[data-error="' + scene + '"]').waitFor();
  }
  console.log('Rendered', screens.length, 'page states and', Object.keys(errors).length, 'error cards');

  await go('/session/order?scene=unsafe');
  await checkLiteral(page, '.reply', hostile);
  await checkLiteral(page, '.file-head code', hostile + '.rs');
  const tab = name => page.getByRole('tab', { name, exact: true }).click();
  await tab(english ? 'Terminal' : '终端');
  await checkLiteral(page, '.terminal-output', hostile);
  const log = english ? 'Raw log' : '原始记录';
  await tab(log);
  await checkLiteral(page, 'ol[aria-label="' + log + '"] li', hostile);
  await tab(english ? 'Checks' : '验收');
  await page.getByText(english ? 'Memories and capability packs in use' : '带入的记忆和能力包', { exact: true }).waitFor();
  assert.equal(await page.locator('main form, main script').count(), 0);
  assert.equal(await page.getByRole('button', { name: '测试按钮' }).count(), 0);
  console.log('Literal scripts, forms and buttons in message, file name, terminal and raw log');
}

function checkRequest(raw) {
  const url = new URL(raw);
  assert.ok(['http://tauri.localhost', 'http://ipc.localhost'].includes(url.origin) ||
    (url.protocol === 'ipc:' && url.host === 'localhost'), 'Unexpected request to ' + url.origin);
}

async function checkNetwork(netlog, requests) {
  assert.ok(requests.length > 0, 'Page request tracking was inactive');
  requests.forEach(checkRequest);
  // Tauri intercepts resource and IPC URLs locally before a network job starts.
  // Inspect all URL records, including startup before the debugger attached.
  const { constants, events } = JSON.parse(await readFile(netlog, 'utf8'));
  const types = constants.logEventTypes;
  const urls = events.filter(event => event.params?.url).map(event => event.params.url);
  for (const path of ['/', '/splash.html', '/tray.html', '/approval.html']) {
    assert.ok(urls.includes('http://tauri.localhost' + path), 'Incomplete startup trace: ' + path);
  }
  urls.forEach(checkRequest);
  // Chromium may connect a datagram socket to determine local IPv6 availability.
  // Distinguish a socket address lookup from any actual payload sent.
  const probes = events.filter(e => e.type === types.UDP_CONNECT && e.params?.address);
  if (probes.length) console.log('WebView2 UDP connect addresses', probes.map(e => e.params.address));
  const sentTypes = Object.entries(types).filter(([name]) => name.endsWith('_BYTES_SENT')).map(([, id]) => id);
  assert.ok(sentTypes.length > 0, 'Missing NetLog byte event definitions');
  const sends = events.filter(e => sentTypes.includes(e.type));
  assert.equal(sends.length, 0, 'WebView2 logged socket payloads');
  console.log('No external requests in', requests.length, 'page requests and', urls.length, 'NetLog URLs');
}

async function checkShutdown(child, exit, profile) {
  await Promise.race([exit, delay(5000, undefined, { ref: false })]);
  assert.equal(child.exitCode, 0, 'The tray quit command did not exit normally');
  // Match only this run's profile, never terminate unrelated Edge processes.
  const remaining = powershell(`
    $ErrorActionPreference = 'Stop'
    for ($i = 0; $i -lt 10; $i++) {
      $children = Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" |
        Where-Object { $_.CommandLine -and $_.CommandLine.Contains($env:TEST_PROFILE) }
      if (!$children) { break }
      Start-Sleep -Milliseconds 250
    }
    $children | ForEach-Object { $_.ProcessId }
  `, { TEST_PROFILE: profile });
  assert.equal(remaining, '', 'WebView2 processes still using the test profile: ' + remaining);
  console.log('Tray quit exited with code 0 and left no WebView2 process using the test profile');
}

async function checkSplash(page, relaunch) {
  await page.locator('video[aria-label]:not([aria-label="iEvolve"])').waitFor({ state: 'attached' });
  const actual = await page.evaluate(() => ({
    lang: document.documentElement.lang, title: document.title, system: navigator.language,
    video: document.querySelector('video').ariaLabel, still: document.querySelector('#still').alt,
  }));
  const expected = relaunch || /^en(-|$)/i.test(actual.system) ? 'en' : 'zh-CN';
  const label = expected === 'en' ? 'Startup animation' : '开机动画';
  assert.equal(actual.lang, expected);
  assert.equal(actual.video, label);
  assert.equal(actual.title, 'iEvolve · ' + label);
  assert.equal(actual.still, actual.title);
  console.log('Startup language', actual.lang, actual.title);
}

// A webview may have a layout while the native window is hidden. Check the
// actual desktop windows by title and process, without granting any new IPC.
function nativePanelState(pid, approvalTitle, trayTitle, visible) {
  const result = powershell(`
    $ErrorActionPreference = 'Stop'
    Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public class PanelState {
  public delegate bool Callback(IntPtr handle, IntPtr parameter);
  [DllImport("user32.dll")] static extern bool EnumWindows(Callback cb, IntPtr param);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr hwnd, StringBuilder s, int len);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
  public static bool Matches(uint target, string approval, string tray, bool visible) {
    bool foundApproval = false, foundTray = false;
    EnumWindows(delegate(IntPtr hwnd, IntPtr param) {
      uint pid;
      GetWindowThreadProcessId(hwnd, out pid);
      if (pid != target) return true;
      var title = new StringBuilder(256);
      GetWindowText(hwnd, title, 256);
      if (title.ToString() == approval) foundApproval = IsWindowVisible(hwnd) == visible;
      if (title.ToString() == tray) foundTray = !IsWindowVisible(hwnd);
      return true;
    }, IntPtr.Zero);
    return foundApproval && foundTray;
  }
}
'@
    for ($i = 0; $i -lt 20; $i++) {
      if ([PanelState]::Matches(${pid}, $env:APPROVAL_TITLE, $env:TRAY_TITLE, $${visible})) { 'ok'; break }
      Start-Sleep -Milliseconds 100
    }
  `, { APPROVAL_TITLE: approvalTitle, TRAY_TITLE: trayTitle });
  assert.equal(result, 'ok', `Expected ${approvalTitle} visible=${visible} and hidden ${trayTitle}`);
}

async function checkPanels(pid, approval, tray, locale, visible) {
  const english = locale === 'en';
  const task = english ? 'Upgrade tokio' : '升级 tokio 到新版本';
  const heading = english ? 'Verified facts' : '程序核对的事实';
  const approvalTitle = 'iEvolve · ' + (english ? 'Approval request' : '请求审批');
  const trayTitle = 'iEvolve · ' + (english ? 'Task progress' : '任务进度');
  for (const page of [approval, tray]) {
    await page.locator('html[lang="' + locale + '"]').waitFor({ state: 'attached' });
  }
  await approval.getByRole('heading', { name: task, exact: true }).waitFor();
  await approval.getByText(heading, { exact: true }).waitFor();
  await tray.locator('.tray-task').getByText(task, { exact: true }).waitFor();
  await tray.getByRole('button', { name: english ? 'Quit' : '退出', exact: true }).waitFor();
  assert.equal(await approval.title(), approvalTitle);
  assert.equal(await tray.title(), trayTitle);
  nativePanelState(pid, approvalTitle, trayTitle, visible);
  console.log(locale, 'approval visible:', visible, 'tray hidden, panel labels and sample task synchronized');
}

async function maximize(page, locale) {
  const english = locale === 'en';
  const controls = page.locator('.win-controls');
  const toggle = name => controls.getByRole('button', { name, exact: true }).click();
  const maximized = () => page.evaluate(() => window.__TAURI_INTERNALS__.invoke('plugin:window|is_maximized'));
  const dimensions = () => page.evaluate(() => [innerWidth, innerHeight]);
  assert.equal(await maximized(), false);
  const before = await dimensions();
  await toggle(english ? 'Maximize' : '最大化');
  await controls.getByRole('button', { name: english ? 'Restore' : '还原' }).waitFor();
  assert.equal(await maximized(), true);
  console.log(locale, 'maximized', before, 'to', await dimensions());
  await checkPages(page, locale);
  await toggle(english ? 'Restore' : '还原');
  await controls.getByRole('button', { name: english ? 'Maximize' : '最大化' }).waitFor();
  assert.equal(await maximized(), false);
  assert.deepEqual(await dimensions(), before);
}

async function run(profile, locale) {
  const relaunch = locale === 'en';
  assert.equal(powershell(`(Get-Process -Name ${app} -ErrorAction SilentlyContinue).Id; exit 0`), '',
    `Close ${app} first. A second launch would activate the existing instance.`);
  if (relaunch) await rm(join(profile, 'EBWebView', 'DevToolsActivePort'), { force: true });
  const netlog = join(profile, 'network-' + locale + '.json');
  const started = performance.now();
  const child = spawn(exe, [], {
    windowsHide: true,
    env: {
      ...process.env,
      WEBVIEW2_USER_DATA_FOLDER: profile,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:
        '--remote-debugging-port=0 --remote-debugging-address=127.0.0.1 --log-net-log="' + netlog + '"',
    },
  });
  const exit = once(child, 'exit');
  let browser;
  let tray;
  try {
    browser = await connect(child, profile);
    const context = browser.contexts()[0];
    context.setDefaultTimeout(6000);
    const requests = [];
    const failures = [];
    context.on('request', request => requests.push(request.url()));
    context.on('weberror', event => failures.push(event.error().message));
    context.on('dialog', async dialog => {
      failures.push('Unexpected dialog: ' + dialog.message());
      await dialog.dismiss();
    });
    // Check the transient splash first, before normal or reduced-motion playback completes.
    const splash = await findWindow(context, 'splash');
    await checkPermissions(splash, 'splash');
    await checkSplash(splash, relaunch);
    const main = await findWindow(context, 'main');
    await main.locator('.home-shortcuts').waitFor();
    const status = await main.evaluate(async () => (await document.fonts.ready).status);
    const readyMs = Math.round(performance.now() - started);
    assert.equal(status, 'loaded', 'Initial home fonts were not ready');
    tray = await findWindow(context, 'tray');
    const approval = await findWindow(context, 'approval');
    await checkPermissions(main, 'main');
    await checkPermissions(approval, 'approval');
    await checkPermissions(tray, 'tray');
    await main.locator('.home textarea').waitFor();
    console.log('Startup rendered the home composer and finished loading bundled fonts');
    if (!splash.isClosed()) await splash.waitForEvent('close');
    if (relaunch) {
      assert.equal(await main.evaluate(() => localStorage.getItem('language')), 'en');
      await main.getByRole('heading', { name: 'What would you like to do today?' }).waitFor();
      console.log('English persisted across process relaunch');
    } else {
      await checkLanguage(main);
      await main.evaluate(() => { location.hash = '/'; });
      await main.locator('.home-shortcuts').waitFor();
    }
    await checkPanels(child.pid, approval, tray, locale, false);
    await measure(main, readyMs);
    await maximize(main, locale);
    await main.evaluate(() => { location.hash = '/settings/general'; });
    await checkView(main, locale, locale);
    await main.evaluate(() => window.__TAURI_INTERNALS__.invoke('show_approval'));
    await checkPanels(child.pid, approval, tray, locale, true);
    const next = relaunch ? 'zh-CN' : 'en';
    await main.getByRole('radio', { name: relaunch ? '简体中文' : 'English', exact: true }).check();
    await checkView(main, next, next);
    await checkPanels(child.pid, approval, tray, next, true);
    await approval.getByRole('button', { name: relaunch ? '稍后处理' : 'Decide later' }).click();
    await checkPanels(child.pid, approval, tray, next, false);
    await tray.evaluate(() => { void window.__TAURI_INTERNALS__.invoke('quit'); });
    await checkShutdown(child, exit, profile);
    assert.deepEqual(failures, []);
    await checkNetwork(netlog, requests);
  } finally {
    if (child.exitCode === null && tray && !tray.isClosed()) {
      await tray.evaluate(() => { void window.__TAURI_INTERNALS__.invoke('quit'); }).catch(() => {});
      await Promise.race([exit, delay(2000, undefined, { ref: false })]);
    }
    if (child.exitCode === null) child.kill();
    await browser?.close().catch(() => {});
  }
}

assert.equal(process.platform, 'win32', 'Requires Windows and WebView2');
await access(exe);
const profile = await mkdtemp(join(tmpdir(), 'ievolve-check-'));
try {
  await run(profile, 'zh-CN');
  await run(profile, 'en');
} finally {
  assert.equal(dirname(profile), resolve(tmpdir()));
  await rm(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
}
