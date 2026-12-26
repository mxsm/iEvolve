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
import { checkLanguage } from './language.mjs';
import { measure } from './performance.mjs';
import { errors } from './scenes.mjs';

const app = process.env.IEVOLVE_ISOLATED_BUILD === '1' ? 'ievolve-verification' : 'ievolve-app';
const exe = fileURLToPath(new URL(`../../../target/release/${app}.exe`, import.meta.url));
const grants = {
  main: [
    'ui_ready', 'show_approval', 'plugin:window|close', 'plugin:window|minimize',
    'plugin:window|is_maximized', 'plugin:window|start_dragging',
    'plugin:window|toggle_maximize', 'plugin:window|internal_toggle_maximize',
  ],
  splash: ['show_splash', 'splash_finished'],
  tray: ['show_main', 'show_approval', 'dismiss', 'quit'],
  approval: ['show_main', 'dismiss', 'plugin:window|start_dragging'],
};
const commands = [...new Set(Object.values(grants).flat()),
  'plugin:window|set_title', 'plugin:window|show', 'plugin:webview|create_webview_window'];
const hostile = '<script>alert(1)</script><form><button>测试按钮</button></form>';

// Each route must display its own content. Hash changes alone do not prove the
// page or its dynamically loaded modules and data reached the screen.
const screens = [
  ['/', '今天想做什么？'],
  ['/?scene=confirm', '发送前确认'],
  ['/session/order', /正在跑/],
  ['/session/order?scene=long', /条消息，核对订单字段和兼容性测试/],
  ['/session/order?scene=large', /validate_discount/],
  ['/session/tokio', '程序核对的事实'],
  ['/session/export', /静态预览/],
  ['/session/pay', 'DSH 断了，手上的改动还在'],
  ['/session/flag', '断在一条命令上，要你看一眼'],
  ['/session/cent', /已经做完/],
  ['/session/login', /已经做完/],
  ['/monitor', /件等你决定/],
  ['/monitor/delivery', '未对应完成标准的改动'],
  ['/monitor/compare', '对账提速到 1 分钟内'],
  ['/manage/memory', /昨晚整理出/],
  ['/manage/packs', '能力包'],
  ['/manage/executors', /家能用/],
  ['/manage/mcp', /仓库带了/],
  ['/manage/skills', /个技能，开工时只带目录/],
  ['/manage/access', /代码会发给/],
  ['/manage/memory?scene=empty', '这个项目还没有记忆'],
  ['/manage/packs?scene=empty', '还没有能力包'],
  ['/manage/executors?scene=empty', '还没有执行器'],
  ['/manage/mcp?scene=empty', '还没有 MCP 服务'],
  ['/manage/skills?scene=empty', '还没有技能'],
  ['/manage/access?scene=empty', '还没有外发记录'],
  ['/settings/general', '常用'],
  ['/settings/model', /现在用/],
  ['/settings/project', '这个项目'],
  ['/settings/learning', '学习和记忆'],
  ['/settings/appearance', '外观和通知'],
  ['/settings/data', '数据和更新'],
  ['/setup', '该拦的都拦住了'],
  ['/setup?scene=sandbox', '沙箱还用不了，先别让它跑命令'],
  ['/?scene=failed', /加载失败/],
  ['/?scene=empty', '还没有项目'],
  ['/?scene=slow', '今天想做什么？'],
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
}

async function checkLiteral(page, selector, expected) {
  const target = page.locator(selector).filter({ hasText: expected });
  await target.waitFor();
  assert.ok((await target.innerText()).includes(expected), selector + ' stripped markup');
  assert.equal(await target.locator('form, button, script').count(), 0, selector + ' created active elements');
}

async function checkPages(page) {
  const go = async hash => {
    await page.evaluate(hash => { location.hash = hash; }, hash);
    if (hash.startsWith('/session/')) {
      const path = hash.split('?')[0];
      await page.locator('.sidebar a[aria-current="page"][href="#' + path + '"]').waitFor();
      await page.locator('.session-tools .bars').waitFor();
    }
  };
  for (const [route, expected] of screens) {
    await go(route);
    await page.locator('main').getByText(expected, { exact: true }).first().waitFor();
    if (route === '/') {
      await page.locator('.home').getByRole('heading', { name: '今天想做什么？' }).waitFor();
      await page.locator('.home textarea[aria-label="任务描述"]').waitFor();
    }
    await page.locator('.titlebar').getByText('示例数据', { exact: true }).waitFor();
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
  await tab('终端');
  await checkLiteral(page, '.terminal-output', hostile);
  await tab('原始记录');
  await checkLiteral(page, 'ol[aria-label="原始记录"] li', hostile);
  await tab('验收');
  await page.getByText('带入的记忆和能力包', { exact: true }).waitFor();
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

async function run() {
  assert.equal(process.platform, 'win32', 'Requires Windows and WebView2');
  await access(exe);
  assert.equal(powershell(`(Get-Process -Name ${app} -ErrorAction SilentlyContinue).Id; exit 0`), '',
    `Close ${app} first. A second launch would activate the existing instance.`);
  const profile = await mkdtemp(join(tmpdir(), 'ievolve-check-'));
  const netlog = join(profile, 'network.json');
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
    await measure(main, readyMs);
    await checkLanguage(main);
    await checkPages(main);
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
    assert.equal(dirname(profile), resolve(tmpdir()));
    await rm(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
  }
}

await run();
