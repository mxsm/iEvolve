// A side-by-side test requires a dedicated Tauri identifier. Installed copies
// carry a per-test marker and use the real executable name.
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import { access, mkdir, mkdtemp, readFile, realpath, rm, writeFile } from 'node:fs/promises';
import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { dirname, join, resolve, toNamespacedPath } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright-core';
import { checkOverflow, checkPixels, checkStillPreview, uhdDisplays } from './display.mjs';

const app = process.env.IEVOLVE_ISOLATED_BUILD === '1' ? 'ievolve-verification' : 'ievolve-app';
const installed = process.env.IEVOLVE_TEST_INSTALL;
const exe = installed ? join(installed, 'ievolve-app.exe')
  : process.env.CARGO_TARGET_DIR ? join(process.env.CARGO_TARGET_DIR, 'release', app + '.exe')
  : fileURLToPath(new URL(`../../../target/release/${app}.exe`, import.meta.url));
if (installed) {
  const marker = await readFile(join(installed, 'ievolve.install'), 'utf8');
  assert.match(marker, /^io\.github\.mxsm\.ievolve\.check[a-f0-9]{24}$/);
  assert.equal(marker, process.env.IEVOLVE_TEST_IDENTIFIER);
  assert.equal(dirname(dirname(await realpath(installed))), await realpath(tmpdir()));
}
const grants = {
  preview: [],
  main: [
    'load_view', 'act', 'follow_session', 'approve', 'side_browser',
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
const sidebarUser = 'Orbit 测试';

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
    const tasks = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('load_view', {
      request: { view: 'tray' }, label: 'tray',
    }).catch(error => error.code));
    if (label === 'tray') {
      assert.deepEqual(tasks, { seq: 0, data: [] });
      const forged = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('show_main', {
        route: '/session/unowned',
      }).then(() => 'allowed', error => error.code));
      assert.equal(forged, 'window_denied');
    } else assert.equal(tasks, 'tray_window_required');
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

// Supply read replies in this renderer test. Neither the fixture
// nor a test transport is present in the installed program. Permission checks
// and project removal use the real shell before and after this test.
async function checkReply(page) {
  await page.evaluate(text => {
    const original = window.fetch;
    const id = 'render-only';
    const name = 'Markup regression';
    const session = { id, name, status: 'term' };
    window.releaseTestSession = () => { session.status = 'idle'; };
    window.fetch = async function (url, init) {
      if (String(url) === 'http://ipc.localhost/load_view') {
        const { request } = JSON.parse(init.body);
        const reply = data => Response.json({ seq: 0, data }, { headers: { 'Tauri-Response': 'ok' } });
        if (request.view === 'projects') return reply([{ id: 'fixture', name, sessions: [session] }]);
        if (request.view === 'session' && request.args.id === id) {
          const held = session.status === 'term';
          return reply({
            id, name, project: 'fixture', mode: 'read', usage: '', who: 'native', running: held, canControl: false, canTakeOver: !held,
            items: [
              ...Array.from({ length: 105 }, (_, i) => ({ kind: 'text', text: String(i) })),
              { kind: 'step', icon: 'eye', text: 'shell', open: 'term' },
              ...Array.from({ length: 19 }, () => ({ kind: 'step', icon: 'eye', text: 'search_scope' })),
              { kind: 'text', text },
            ],
            ...(held && { problem: { code: 'terminal', choices: [] } }),
            tabs: ['diff', 'term', 'check', 'plan'], plan: [text],
            files: [{ dir: '', name: 'note', token: 'saved', add: 1, del: 0, count: 1, why: '' }],
            commands: [{ cmd: 'echo sample', state: 'ok', result: '0' }],
            checks: { total: 1, passed: 1, running: 0 }, verdict: 'notVerified',
            criteria: [{ name: 'Suite', state: 'ok', from: 'ievolve-checks.json' }], carried: [], scope: [],
          });
        }
        if (request.view === 'diff' && request.args.id === id && request.args.token === 'saved') {
          return reply({ offset: 0, total: 1, rows: [{ sign: '+', n: 1, text }] });
        }
        if (request.view === 'output' && request.args.id === id) {
          return reply({ offset: 0, total: 1, rows: [text] });
        }
      }
      return original.call(this, url, init);
    };
    window.restoreReader = () => { window.fetch = original; delete window.restoreReader; delete window.releaseTestSession; };
    location.hash = '/session/' + id;
  }, hostile);
  try {
    await checkLiteral(page, '.reply', hostile);
    const activity = page.locator('.chat-activity > button');
    const steps = page.locator('.activity-details .chat-step');
    assert.equal(await activity.count(), 1);
    assert.equal(await steps.count(), 0);
    await activity.press('Enter');
    await steps.last().waitFor();
    assert.equal(await steps.count(), 20);
    // Wait for the virtual row to include the newly disclosed list.
    await page.waitForFunction(() => {
      const row = document.querySelector('.activity-details')?.closest('[data-index]');
      const next = row?.nextElementSibling;
      return next && next.getBoundingClientRect().top >= row.getBoundingClientRect().bottom;
    }, undefined, { timeout: 5000 });
    assert.ok(await activity.evaluate(button => {
      const log = button.closest('.chat-log').getBoundingClientRect();
      const rect = button.getBoundingClientRect();
      return document.activeElement === button && rect.top >= log.top && rect.bottom <= log.bottom;
    }), 'Opening activity moved the focused summary out of view');
    await activity.press('Space');
    await steps.first().waitFor({ state: 'detached' });
    console.log('Collapsed 20 tool calls into one keyboard-accessible row in a virtual conversation');
    assert.equal(await page.locator('main form, main script, main .reply button').count(), 0);
    assert.equal(await page.getByRole('button', { name: '测试按钮' }).count(), 0);
    await page.locator('.inspector-all').click();
    const panel = page.locator('.session-panel');
    assert.equal(await panel.getByRole('tab').count(), 5);
    await checkLiteral(page, '.session-panel .diff-line', hostile);
    assert.equal(await panel.locator('textarea,select,button.diff-line').count(), 0);
    await panel.getByRole('tab', { name: /^(Files|文件)$/ }).click();
    await checkLiteral(page, '.source-line', hostile);
    await panel.getByRole('tab', { name: /^(Terminal|终端)$/ }).click();
    await panel.getByText('echo sample').waitFor();
    await checkLiteral(page, '.terminal-output', hostile);
    assert.equal(await panel.locator('input,textarea,[contenteditable]').count(), 0);
    await panel.getByRole('tab', { name: /^(Checks|验证)$/ }).click();
    await panel.getByText(/^(Task not verified|任务未验证)$/).waitFor();
    await panel.getByText('Suite', { exact: true }).waitFor();
    await panel.getByRole('tab', { name: /^(Plan|计划)$/ }).click();
    await checkLiteral(page, '.plan-steps li', hostile);
    const held = page.locator('[data-error="terminal"]');
    await held.getByText(/^(Running in the terminal|正在终端中运行)$/).waitFor();
    assert.equal(await held.getByRole('button').count(), 1);
    await held.getByRole('button', { name: /^(Review checks|查看验收)$/ }).click();
    await panel.getByText('Suite', { exact: true }).waitFor();
    console.log('Locked session exposed only the read-only checks panel from the error card');
    const takeOver = page.getByRole('button', { name: /^(Take over session|接手会话)$/ });
    assert.equal(await takeOver.count(), 0);
    await page.evaluate(() => window.releaseTestSession());
    await takeOver.waitFor();
    const modes = page.locator('.take-over select');
    assert.equal(await modes.inputValue(), 'read');
    assert.deepEqual(await modes.locator('option').evaluateAll(options => options.map(o => o.value)), ['read', 'each']);
    console.log('Takeover appeared only after terminal release and defaulted to read-only');
    console.log('Verified all five read-only tabs, a separate task verdict and inert untrusted content');
  } finally {
    await page.evaluate(() => { window.restoreReader(); location.hash = '/'; });
  }
  await page.locator('.language-compact').waitFor();
  console.log('Packaged reply rendered hostile IPC text without creating active content');
}

async function checkPolicy(page) {
  const blocked = await page.evaluate(async () => {
    let violation = false;
    const note = event => { if (event.effectiveDirective.startsWith('script-src')) violation = true; };
    document.addEventListener('securitypolicyviolation', note);
    const script = document.createElement('script');
    script.textContent = 'window.unexpectedInlineScript = true';
    document.head.append(script);
    await new Promise(resolve => setTimeout(resolve, 150));
    script.remove();
    document.removeEventListener('securitypolicyviolation', note);
    return violation && !window.unexpectedInlineScript;
  });
  assert.ok(blocked, 'The package must block inline scripts through CSP');
}

async function checkLocale(page, locale) {
  const english = locale === 'en';
  await page.locator('html[lang="' + locale + '"]').waitFor({ state: 'attached' });
  await page.getByRole('radio', { name: english ? 'English' : '简体中文', checked: true }).waitFor();
  const settings = await page.locator('.pref-nav').isVisible();
  await page.getByRole('navigation', { name: settings ? (english ? 'Settings' : '设置') : (english ? 'Sidebar' : '侧栏') }).waitFor();
  await page.locator('.titlebar').getByRole('button', { name: english ? 'Close' : '关闭', exact: true }).waitFor();
  assert.equal(await page.getByText(/^(Sample data|示例数据)$/).count(), 0);
}

async function checkSidebarUser(page) {
  if (await page.locator('.pref-back').isVisible()) await page.locator('.pref-back').click();
  const user = page.locator('button.side-user').filter({ hasText: sidebarUser });
  const menu = page.locator('.side-profile [role="menu"]');
  await user.click();
  await menu.filter({ hasText: sidebarUser }).waitFor();
  await page.keyboard.press('Escape');
  await menu.waitFor({ state: 'detached' });
  assert.ok(await user.evaluate(button => document.activeElement === button), 'Profile did not restore focus');
  console.log('Sidebar and profile showed the test user and Escape returned focus');
}

async function checkPreview(page, project, tray, pid) {
  const requests = [];
  let leaked = 0;
  const sink = createServer((_, res) => { leaked++; res.end(); });
  const server = createServer((req, res) => {
    requests.push([req.method, req.url, req.headers.host, req.headers.cookie, req.headers.authorization]);
    const url = 'http://127.0.0.1:' + sink.address().port;
    res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
    res.end(`<script>fetch("${url}")</script><button onclick="fetch('${url}')">Cart quantity</button>
      <img src="${url}"><iframe src="${url}"></iframe><input value="private"><p>Other content</p>`);
  });
  const open = (port, allow) => page.evaluate(async ({ project, port, allow }) => {
    const { invoke } = window.__TAURI_INTERNALS__;
    const pending = invoke('act', { action: { type: 'openPreview', project, port } });
    for (let i = 0; i < 100; i++) {
      const { data } = await invoke('load_view', { request: { view: 'knowledgeReview', args: { project } } });
      if (data) {
        if (!data.facts.some(f => f.value.includes('127.0.0.1:' + port))) throw new Error('Wrong preview destination');
        if (allow) await invoke('plugin:window|close');
        await invoke('approve', { answer: { id: data.session, request: data.id, digest: data.digest, allow } });
        return pending;
      }
      await new Promise(resolve => setTimeout(resolve, 40));
    }
    throw new Error('Missing preview review');
  }, { project, port, allow });
  try {
    await once(sink.listen(0, '127.0.0.1'), 'listening');
    await once(server.listen(0, '127.0.0.1'), 'listening');
    const { port } = server.address();
    assert.equal((await open(port, false)).reason.code, 'approval_declined');
    assert.deepEqual(requests, []);
    assert.deepEqual(await open(port, true), { kind: 'done' });
    const preview = await findWindow(page.context(), 'preview');
    nativePanelState(pid, 'iEvolve', '', false);
    await tray.evaluate(() => window.__TAURI_INTERNALS__.invoke('show_main'));
    console.log('The host finished a pending request with the native main window hidden.');
    await checkPermissions(preview, 'preview');
    await checkPolicy(preview);
    assert.equal(await preview.locator('main script, img, iframe, input, [onclick]').count(), 0);
    await preview.getByRole('button', { name: 'Cart quantity' }).click();
    const { data } = await page.evaluate(project => window.__TAURI_INTERNALS__.invoke('load_view', {
      request: { view: 'previewPick', args: { project } },
    }), project);
    assert.equal(data.tag, 'button');
    assert.equal(data.text, 'Cart quantity');
    assert.match(data.revision, /^[a-f0-9]{32}-\d+$/);
    assert.deepEqual(requests, [['GET', '/', '127.0.0.1:' + port, undefined, undefined]]);
    assert.equal(leaked, 0);
    await preview.close();
    await once(server.close(), 'close');
    assert.equal((await open(port, true)).reason.code, 'preview_unavailable');
    await tray.evaluate(() => window.__TAURI_INTERNALS__.invoke('show_main'));
    assert.equal(leaked, 0);
    console.log('The isolated preview returned only the selected button. A stopped server did not block the project.');
  } finally {
    if (server.listening) server.close();
    sink.close();
  }
}

// Only capture the disposable profile. Hide host paths and never open a
// credential picker or include the contents of the system credential store.
async function captureNative(page, locale, name) {
  const output = process.env.IEVOLVE_TEST_NATIVE_SCREENSHOTS;
  const uhd = process.env.IEVOLVE_TEST_UHD === '1' && ['setup', 'home-chip', 'review-files', 'appearance', 'profile', 'browser'].includes(name);
  if (output) {
    await mkdir(output, { recursive: true });
    await snapshot(page, output, name + '-' + locale);
  }
  if (!uhd) return;

  const session = await page.context().newCDPSession(page);
  try {
    for (const display of uhdDisplays) {
      const { width, height, scale } = display;
      await session.send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: scale, mobile: false });
      const label = `${name}-${locale}-4k-${scale * 100}`;
      if (name === 'browser') await page.waitForFunction(() => {
        const canvas = document.querySelector('.browser-stage canvas');
        return Math.abs(canvas.width - canvas.clientWidth * devicePixelRatio) < 3 &&
          Math.abs(canvas.height - canvas.clientHeight * devicePixelRatio) < 3;
      });
      await snapshot(page, output, label, display, session);
      console.log('WebView2 checked', label, 'at 3840x2160');
    }
  } finally {
    try { await session.send('Emulation.clearDeviceMetricsOverride'); }
    finally { await session.detach(); }
  }
}

async function snapshot(page, output, label, display, session) {
  await page.evaluate(async () => {
    await document.fonts.ready;
    await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
  });
  const privateFields = '[data-profile] code, dialog.connection-review dd bdi';
  // Fail closed if a future layout moves a Windows path outside these fields.
  assert.ok(await page.evaluate(selector => [...document.querySelectorAll('body *')].every(node =>
    !node.getClientRects().length || node.closest(selector) ||
    node.closest('details:not([open]) > :not(summary)') ||
    [...node.childNodes].every(child => child.nodeType !== Node.TEXT_NODE || !/[A-Za-z]:[\\/]/.test(child.textContent))
  ), privateFields), 'Unexpected path in a native capture');
  if (display) {
    // WebView2 can report fractional device scales, even at 100%.
    const measured = await page.evaluate(() => [
      innerWidth, innerHeight, Math.round(innerWidth * devicePixelRatio), Math.round(innerHeight * devicePixelRatio),
    ]);
    assert.deepEqual(measured, [display.width, display.height, 3840, 2160], label);
    await checkOverflow(page, label);
  }
  const mask = page.locator(privateFields);
  const image = display ? await captureSurface(page, session, privateFields)
    : await page.screenshot({ mask: [mask], maskColor: '#77777e', scale: 'css', animations: 'disabled' });
  if (display) checkPixels(image, display, label);
  if (output) await writeFile(join(output, label + '.png'), image);
}

// Playwright's default clip also applies the host monitor's scaling in WebView2.
// Read the emulated surface directly and keep the same fields private.
async function captureSurface(page, session, privateFields) {
  const restore = await page.evaluateHandle(selector => {
    const nodes = [...document.querySelectorAll(selector)];
    const previous = nodes.map(node => node.style.opacity);
    for (const node of nodes) node.style.opacity = '0';
    return () => nodes.forEach((node, i) => { node.style.opacity = previous[i]; });
  }, privateFields);
  try {
    assert.ok(await page.locator(privateFields).evaluateAll(nodes => nodes.every(node => getComputedStyle(node).opacity === '0')));
    const { data } = await session.send('Page.captureScreenshot', { format: 'png' });
    return Buffer.from(data, 'base64');
  } finally {
    await restore.evaluate(undo => undo());
    await restore.dispose();
  }
}

async function checkProjectRow(scope, canonical) {
  const label = await scope.locator('.native-approval dd bdi').textContent();
  assert.ok(label && !label.startsWith('\\\\?\\') && toNamespacedPath(label) === canonical,
    'The project row should identify the exact folder without a Windows namespace prefix');
}

async function declineProvider(page, tray, id, provider, locale) {
  const dialog = page.locator('dialog.connection-review');
  await dialog.waitFor();
  const previous = await tray.evaluate(async () =>
    (await window.__TAURI_INTERNALS__.invoke('load_view', { request: { view: 'approval' } })).data);
  assert.equal(previous.native.provider, provider);
  assert.equal(previous.native.op, 'grant');
  assert.equal(previous.native.host, 'api.' + provider + '.com');
  assert.match(previous.native.project, /recent-folder/);
  assert.equal(previous.session, 'knowledge-' + id);
  await checkProjectRow(dialog, previous.native.project);
  await captureNative(page, locale, 'grant-' + provider);
  if (provider === 'openai') {
    const panel = await findWindow(page.context(), 'approval');
    // A previous prompt can stay pinned if the main window lost focus. Reopen to review this one.
    await panel.evaluate(() => window.__TAURI_INTERNALS__.invoke('dismiss'));
    await page.evaluate(() => window.__TAURI_INTERNALS__.invoke('show_approval'));
    await panel.locator('[data-live-approval]').filter({ hasText: previous.native.host }).waitFor();
    await checkProjectRow(panel, previous.native.project);
    // A decision made in the main window must immediately retire the detached controls.
    await dialog.locator('button[aria-keyshortcuts=Escape]').click();
    await panel.locator('.expired-review').waitFor();
    assert.equal(await panel.locator('[data-live-approval]').count(), 0);
    await panel.locator('header button').click();
    console.log('A decision in the main window retired the separate prompt', locale);
  } else await page.keyboard.press('Escape');
  await dialog.waitFor({ state: 'detached' });
  const duplicate = await tray.evaluate(answer =>
    window.__TAURI_INTERNALS__.invoke('approve', { answer }), {
    id: previous.session, request: previous.id, digest: previous.digest, allow: true,
  });
  assert.equal(duplicate.kind, 'stale');
  const current = await page.evaluate(async project =>
    (await window.__TAURI_INTERNALS__.invoke('load_view', {
      request: { view: 'nativeConnections', args: { project } },
    })).data, id);
  assert.deepEqual(current.providers.map(row => row.provider), ['openai', 'deepseek']);
  assert.ok(current.providers.every(row => !row.granted && !row.configured));
  assert.equal(current.profiles.length, 6);
  console.log('Declined', provider, 'and rejected a second decision from the tray', locale);
}

async function checkLocalChoice(page, project, locale, canonical) {
  const permission = page.locator('button.draft-permission');
  const editor = page.locator('.home textarea');
  const inspect = page.locator('main.access-setup');
  const preferences = () => page.evaluate(async () =>
    (await window.__TAURI_INTERNALS__.invoke('load_view', { request: { view: 'preferences' } })).data.values);
  await permission.click();
  assert.equal(await page.getByRole('menuitemradio').count(), 2);
  await captureNative(page, locale, 'permission');
  await page.keyboard.press('End');
  await page.keyboard.press('Enter');
  await inspect.waitFor({timeout:45000});
  assert.match(await inspect.innerText(), /outside the project|项目外的文件/);
  assert.equal((await preferences()).startup, 'readOnly');
  await captureNative(page, locale, 'access');
  await page.locator('[data-enable-access]').click();
  const prompt = page.locator('dialog.connection-review');
  await prompt.waitFor();
  await checkProjectRow(prompt, canonical);
  await page.keyboard.press('Enter');
  assert.ok(await prompt.isVisible());
  await page.keyboard.press('Escape');
  await page.locator('main.access-setup [role=alert]').waitFor();
  assert.equal((await preferences()).startup, 'readOnly');
  const files = page.locator('[data-review-files]');
  await files.click();
  await prompt.waitFor();
  await checkProjectRow(prompt, canonical);
  assert.match(await prompt.innerText(), /keep commands disabled|一直禁用命令/);
  await captureNative(page, locale, 'review-files');
  await page.keyboard.press('Escape');
  await page.getByRole('alert').filter({text:/File review was declined|已拒绝文件审批/}).waitFor();
  assert.equal((await preferences()).startup, 'readOnly');
  await files.click();
  await prompt.getByRole('button', { name: /Allow file reviews|允许文件审批/ }).click();
  await page.getByRole('button', { name: /Permissions, Review edits only|授权方式.*仅审批文件修改/ }).waitFor();
  const restricted = await preferences();
  assert.equal(restricted.startup, 'fileReview');
  assert.equal(restricted.mode, 'read');
  assert.equal(await editor.inputValue(), 'Read the greeting');
  await page.evaluate(id => { location.hash = '/setup?scene=access&project=' + id; }, project);
  await inspect.waitFor({timeout:45000});
  if (locale === 'en') {
    await page.locator('[data-enable-access]').click();
    await prompt.getByRole('button', { name: 'Enable command requests' }).click();
    await page.getByRole('button', { name: 'Permissions, Ask for approval' }).waitFor();
    const after = await preferences();
    assert.equal(after.startup, 'local');
    assert.equal(after.mode, 'read');
    assert.equal(await editor.inputValue(), 'Read the greeting');
    await page.evaluate(id => { location.hash = '/setup?scene=access&project=' + id; }, project);
    await inspect.waitFor({timeout:45000});
  }
  await page.locator('[data-setup-read]').click();
  await page.getByRole('button',{ name: /Permissions, Read only|授权方式.*只读/ }).waitFor();
  assert.equal((await preferences()).startup, 'readOnly');
  assert.equal(await editor.inputValue(), 'Read the greeting');
  console.log('Verified separate file review and local command decisions, and retained draft', locale);
}

async function checkDefaultModelPicker(page, locale) {
  const select = page.locator('.pref-select select:has(optgroup)');
  const previous = await select.inputValue();
  if (!await page.evaluate(() => CSS.supports('appearance: base-select'))) return;
  await select.press('Space');
  await page.locator('.pref-select select:open option:checked').waitFor();
  await select.evaluate(async control => {
    await Promise.all(control.getAnimations({ subtree: true }).map(animation => animation.finished));
  });
  const trigger = await select.boundingBox();
  const selected = await select.locator('option:checked').boundingBox();
  await captureNative(page, locale, 'default-model');
  assert.ok(selected.y >= trigger.y + trigger.height || selected.y + selected.height <= trigger.y,
    'The open menu must leave its trigger visible');
  assert.ok(Math.abs(selected.x + selected.width - trigger.x - trigger.width) < 16,
    'The selected row ends just inside the right edge of the control');
  await page.keyboard.press('End');
  assert.equal(await select.inputValue(), previous);
  await page.keyboard.press('Escape');
  assert.ok(await select.evaluate(control => !control.matches(':open') && document.activeElement === control));
  assert.equal(await select.inputValue(), previous);
  console.log('Checked model menu alignment, keyboard navigation and dismissal');
}

// Exercise a real, separate Edge profile. The fixture must not inherit Tauri,
// and opening the side pane must not navigate away from an unfinished draft.
async function checkBrowser(page, locale) {
  const server = createServer((request,response) => {
    const submitted = request.url === '/?tokens=12500';
    response.writeHead(200, {'Content-Type':'text/html; charset=utf-8', 'Cache-Control':'no-store'});
    response.end(`<!doctype html><meta charset="utf-8"><title>${submitted ? 'Total' : 'Calculator'}</title>
      <style>
        *{box-sizing:border-box}body{margin:0;color:#f2f2f3;background:#131519;font:15px system-ui}
        form{display:flex;padding:20px;gap:8px;border-bottom:1px solid #353639}
        input,button{border:1px solid #414449;background:#212328;color:inherit;font:inherit;
          border-radius:9px;height:38px;padding-inline:14px}input{min-width:0;width:160px}
        button{background:#eee;color:#151619;cursor:pointer}main{padding:36px}
        h1{font-size:25px;font-weight:550}p{color:#9da1ac}strong{font-size:40px;font-weight:500}
        section{background:#1d2025;border:1px solid #303239;padding:24px;border-radius:18px;margin:28px 0}
        div{background:linear-gradient(to right,#84aef5 0 70%,#bfa3fc 70%);height:10px;border-radius:8px;margin:32px 0 16px}
      </style>
      <form><input name="tokens" placeholder="Tokens" value="${submitted ? '12500' : ''}"><button>计算</button></form>
      <main><h1>Token 费用估算</h1><p>本地示例 · 每百万 Token 计价</p>
      <section><p>本次预估费用</p><strong>${submitted ? '$0.125' : '—'}</strong>
      <div></div>输入 70%　 ·　 输出 30%</section></main>
      <script>if(window.__TAURI_INTERNALS__) document.title='Unexpected host bindings';</script>`);
  });
  server.listen(0,'127.0.0.1');
  await once(server,'listening');
  try {
    const start = 'http://127.0.0.1:' + server.address().port + '/';
    await page.keyboard.press('Control+t');
    const input = page.locator('.browser-url input');
    await input.fill('file:///not-allowed');
    await input.press('Enter');
    await page.locator('.browser-empty').filter({hasText:'HTTP'}).waitFor();
    await input.fill(start);
    await input.press('Enter');
    const canvas = page.locator('.browser-stage canvas');
    async function ready(title) {
      await page.waitForFunction(title =>
        document.querySelector('.browser-stage canvas')?.getAttribute('aria-label') === title ||
        !!document.querySelector('.browser-empty button'), title, {timeout:18000});
      assert.equal(await canvas.getAttribute('aria-label'),title, await page.locator('.browser-stage').innerText());
    }
    await ready('Calculator');
    await canvas.click({position:{x:77,y:38}});
    await page.keyboard.type('12500');
    await canvas.click({position:{x:211,y:38}});
    await ready('Total');
    await captureNative(page,locale,'browser');
    await page.locator('.browser-bar > button').first().click();
    await ready('Calculator');
    await page.locator('.browser-bar > button').nth(1).click();
    await ready('Total');
    await page.keyboard.press('Control+w');
    await page.locator('.side-browser').waitFor({state:'detached'});
    console.log('Sidebar Edge page confirmed typed input, mouse clicks, history and host isolation',locale);
  } finally {
    server.closeAllConnections();
    server.close();
  }
}

async function checkCatalog(page, profile, locale, tray, pid, approval) {
  const project = join(profile, 'recent-folder');
  await mkdir(join(project, '.git'), { recursive: true });
  await writeFile(join(project, '.git', 'HEAD'), 'ref: refs/heads/verify/home\n');
  await writeFile(join(project, 'greeting.txt'), 'Hello');
  await writeFile(join(project, '.env'), 'SYNTHETIC=sample');
  const path = toNamespacedPath(await realpath(project));
  const id = createHash('sha256').update(path, 'utf16le').digest('hex');
  const file = join(profile, 'home', '.ievolve', 'recent-projects.json');
  await writeFile(file, JSON.stringify([{ id, path }]));
  const item = page.locator('.side-project').getByText('recent-folder', { exact: true });
  await item.waitFor();
  const projects = await page.evaluate(() =>
    window.__TAURI_INTERNALS__.invoke('load_view', { request: { view: 'projects' } }));
  assert.deepEqual(projects.data, [{ id, name: 'recent-folder', available: true, sessions: [] }]);
  const denied = await page.evaluate(project => window.__TAURI_INTERNALS__.invoke('act', {
    action: { type: 'start', project, text: 'Write a greeting', mode: 'each', who: 'native' },
  }), id);
  assert.equal(denied.reason.code, 'setup_read_only');
  const draft = page.locator('.home textarea');
  await page.locator('.home-meta').getByText('verify/home', { exact: true }).waitFor();
  await page.locator('.home-emblem img').evaluate(el => el.decode());
  await draft.fill('Read @');
  const files = page.locator('.context-suggestions');
  await files.getByText('greeting.txt', { exact: true }).waitFor();
  assert.doesNotMatch(await files.innerText(), /\.env|HEAD/);
  await draft.press('Enter');
  assert.equal(await draft.inputValue(), 'Read ');
  await page.locator('.context-chips button').getByText('greeting.txt').waitFor();
  await captureNative(page, locale, 'home-chip');
  await page.locator('.context-chips button').click();
  await draft.fill('Read the greeting');
  assert.equal(await page.getByRole('button', { name: /^(Change theme|切换主题)$/ }).count(), 0);
  for (const mode of ['light', 'dark', 'system', locale === 'en' ? 'light' : 'dark']) {
    await page.locator('.side-foot a').click();
    await page.locator('.pref-nav a[href^="#/settings/appearance"]').click();
    const theme = page.locator(`[data-theme-choice="${mode}"]`);
    await theme.click();
    await page.waitForFunction(async expected => {
      const result = await window.__TAURI_INTERNALS__.invoke('load_view', { request: { view: 'preferences' } });
      return result.data.values.theme === expected && (expected === 'system' || document.documentElement.dataset.theme === expected);
    }, mode);
    await page.locator('.pref-back').click();
    assert.equal(await draft.inputValue(), 'Read the greeting');
  }
  console.log('Switched light, dark and system themes without losing the new task');
  await checkLocalChoice(page, id, locale, path);
  const model = page.locator('button.home-model');
  const defaults = await model.innerText();
  await model.click();
  const picker = page.locator('.model-popover');
  assert.equal(await model.locator('svg[aria-hidden=true]').count(), 2);
  assert.equal(await picker.getByRole('radio').count(), 6);
  await page.keyboard.press('End');
  assert.ok(await picker.getByRole('radio', { name: 'DeepSeek V4 Pro' }).evaluate(el => el === document.activeElement));
  await page.keyboard.press('Enter');
  await declineProvider(page, tray, id, 'deepseek', locale);
  await page.locator('button.home-model:enabled').waitFor();
  assert.equal(await model.innerText(), defaults);
  assert.equal(await draft.inputValue(), 'Read the greeting');
  await model.click();
  await picker.getByRole('slider').press('Home');
  assert.equal(await picker.locator('.effort-flow').count(), 0);
  await picker.getByRole('slider').press('End');
  assert.equal(await picker.getByRole('slider').inputValue(), '5');
  const glow = picker.locator('.effort-flow');
  const motion = () => glow.evaluate(el => el.getAnimations({ subtree: true }).length);
  await page.emulateMedia({ reducedMotion: 'no-preference', forcedColors: 'none' });
  assert.deepEqual(await glow.evaluate(el => el.getAnimations({ subtree: true }).map(a => a.effect.getTiming().duration)), [2800, 2800]);
  const [start, end] = await glow.evaluate(el => {
    const animations = el.getAnimations({ subtree: true });
    return [0.2, 0.5].map(progress => {
      for (const animation of animations) {
        animation.pause();
        animation.currentTime = animation.effect.getTiming().duration * progress;
      }
      const point = new DOMMatrixReadOnly(getComputedStyle(el, '::before').transform).m41;
      const stars = getComputedStyle(el, '::after').backgroundPositionX.split(',').map(parseFloat);
      return [point, ...stars];
    });
  });
  assert.ok(end.every((x, i) => x < start[i]), 'The light and every star layer must travel left');
  await captureNative(page, locale, 'models');
  await page.emulateMedia({ reducedMotion: 'reduce' });
  assert.equal(await motion(), 0);
  await page.emulateMedia({ forcedColors: 'active', reducedMotion: 'no-preference' });
  assert.ok(await glow.isHidden());
  assert.ok(await picker.getByRole('slider').isVisible());
  await page.emulateMedia({ reducedMotion: null, forcedColors: null });
  assert.equal(await picker.getByRole('slider').inputValue(), '5');
  await page.keyboard.press('Escape');
  await page.locator('.home[data-ready]').waitFor();
  assert.match(await model.innerText(), /GPT-6\.1 Terra/);
  assert.equal(await draft.inputValue(), 'Read the greeting');
  assert.ok(await page.locator('.home .send').isDisabled());
  await draft.press('Enter');
  assert.equal(await draft.inputValue(), 'Read the greeting');
  assert.ok(await page.locator('.home-connect').isVisible());
  await model.click();
  await picker.getByRole('button', { name: /Restore default model and effort|恢复默认模型与强度/ }).click();
  await page.keyboard.press('Escape');
  await page.locator('.home[data-ready]').waitFor();
  assert.equal(await model.innerText(), defaults);
  console.log('The session model and effort respected project consent and reset to the saved defaults');
  assert.equal(await draft.inputValue(), 'Read the greeting');
  assert.equal(await page.locator('.home button[aria-label="Insert sample task"], .home button[aria-label="插入示例任务"]').count(), 0);
  const after = await page.evaluate(() =>
    window.__TAURI_INTERNALS__.invoke('load_view', { request: { view: 'projects' } }));
  assert.deepEqual(after.data, projects.data);
  console.log('An unapproved project kept its draft and created no session');
  if (process.env.IEVOLVE_TEST_BROWSER === '1') {
    await checkBrowser(page,locale);
    assert.equal(await draft.inputValue(),'Read the greeting');
  }
  for (const path of ['spaces','reviews','plugins']) {
    await page.locator('.side-tabs a[href^="#/'+path+'"]').click();
    await page.locator('.app[data-screen="/'+path+'"] .desktop-destination h1').waitFor();
    if (path === 'spaces') await page.locator('.space-list').getByText('recent-folder', {exact:true}).first().waitFor();
    if (path === 'reviews') assert.equal(await page.locator('.review-rows article').count(), 0);
    if (path === 'plugins') assert.equal(await page.locator('.desktop-plugins a').count(), 4);
  }
  await page.locator('.side-tabs a[href^="#/settings/profile"]').click();
  await page.locator('.profile-stats').waitFor();
  assert.equal(await page.locator('.stats-body dd').first().textContent(), '0');
  await captureNative(page, locale, 'profile');
  await page.locator('.pref-back').click();
  assert.equal(await draft.inputValue(), 'Read the greeting');
  console.log('Runtime destinations and local activity used only the temporary project');
  await page.locator('.side-tabs button[aria-expanded=false]').click();
  await page.locator('a[href^="#/monitor"]').click();
  await page.locator('main.overview').waitFor();
  assert.equal(await page.locator('.monitor-task').count(), 0);
  await page.locator('.section-tabs a[href^="#/monitor/compare"]').click();
  await page.locator('main.comparison .comparison-setup').waitFor();
  assert.ok(await page.locator('.comparison-setup button').isDisabled());
  assert.equal(await page.locator('.comparison .candidate').count(), 0);
  console.log('Comparison requires available workers and checks and has no preloaded result');
  await page.getByRole('link', { name: /^(Project memory|项目记忆)$/ }).click();
  await page.locator('main.knowledge [data-memory-empty]').waitFor();
  await page.locator(`a[href="#/manage/packs?project=${id}"]`).click();
  await page.locator('main.knowledge [data-packs-empty]').waitFor();
  assert.equal(await page.locator('main.knowledge .pack-entry').count(), 0);
  await page.locator('.side-tabs a[href^="#/manage/executors"]').click();
  await page.locator(`a[href="#/manage/skills?project=${id}"]`).click();
  await page.locator('[data-usage="explain-code"]').waitFor();
  assert.equal(await page.locator('main.tool-settings form').count(), 0);
  await page.locator('.pref-nav a[href^="#/manage/access"]').click();
  await page.locator('.pref-nav [aria-current][href^="#/manage/access"]').waitFor();
  await page.locator('main [data-policy="local"]').waitFor({state:'attached'});
  assert.equal(await page.locator('main [data-connection]').count(), 0);
  assert.equal(await page.locator('main [data-domain]').count(), 0);
  await page.locator('.pref-back').click();
  await page.getByRole('link',{ name:/^(Project memory|项目记忆)$/ }).click();
  await page.locator(`.side-tabs a[href="#/manage/executors?project=${id}"]`).click();
  await page.locator('[data-executor="native"]').waitFor();
  assert.equal(await page.locator('[data-executor]').count(), 4);
  assert.equal(await page.locator('[data-executor="native"] [data-exercise]').count(), 0);
  await page.locator(`a[href="#/manage/mcp?project=${id}"]`).click();
  await page.locator('[data-server-form]').waitFor();
  assert.equal(await page.locator('[data-mcp-service]').count(), 0);
  console.log('Management loaded an empty temporary project without example data or an unapproved trial');
  await page.locator('.pref-nav a[href^="#/settings/general"]').click();
  const settings = page.locator('main [data-settings-form]');
  const choice = settings.locator('select').first();
  const previous = await choice.inputValue();
  await captureNative(page, locale, 'general');
  const next = previous === 'plain' ? 'modified' : 'plain';
  await choice.selectOption(next);
  await page.waitForFunction(expected => {
    const select = document.querySelector('main [data-settings-form] select');
    return select && !select.disabled && select.value === expected;
  }, next);
  const prefsFile = join(profile, 'home', '.ievolve', 'preferences.json');
  const saved = JSON.parse(await readFile(prefsFile, 'utf8'));
  assert.equal(saved.modifiedEnter, next === 'modified');
  assert.equal(saved.mode, 'read');
  assert.equal(saved.maxMicros, null);
  await page.locator('.pref-nav a[href^="#/settings/model"]').click();
  await page.locator('.provider-row').first().waitFor();
  assert.equal(await page.locator('.provider-row').count(), 2);
  assert.equal(await page.locator('.provider-row [data-configured="true"]').count(), 0);
  assert.equal(await page.locator('input[type=file], input[type=password]').count(), 0);
  await captureNative(page, locale, 'native');
  await checkDefaultModelPicker(page, locale);
  const openai = page.locator('.provider-row button').getByText('OpenAI', { exact: true });
  await openai.click();
  await declineProvider(page, tray, id, 'openai', locale);
  await page.locator('.provider-row button:enabled').first().waitFor();
  await page.locator('.pref-nav a[href^="#/settings/project"]').click();
  await page.locator('details:has(#folders) summary').waitFor();
  await captureNative(page, locale, 'project');
  await page.locator('details:has(#folders) summary').click();
  await page.locator('#folders').waitFor();
  await page.locator('.pref-nav a[href^="#/settings/learning"]').click();
  await page.locator('main input[type=checkbox]').first().waitFor();
  await captureNative(page, locale, 'learning');
  await page.locator('.pref-nav a[href^="#/settings/appearance"]').first().click();
  await settings.waitFor();
  const notification = settings.locator('input[type=checkbox]').last();
  assert.equal(await settings.locator('input[type=checkbox]:not(.look-editor *)').count(), 5);
  assert.equal(await settings.locator('.look-editor input[type=checkbox]').count(), 2);
  await captureNative(page, locale, 'appearance');
  const startup = settings.getByRole('checkbox', { name: /^(Startup animation|开机动画)$/ });
  assert.ok(await startup.isChecked());
  for (const enabled of [false, true]) {
    await startup.click();
    assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem('appearance')).startup), enabled);
  }
  const motionSetting = settings.getByRole('checkbox', { name: /^(Reduce motion|减少动画)$/ });
  const scale = settings.locator('select').filter({has:page.locator('option[value="125"]')});
  for (const [percent, size, calm] of [['125', 'extra', true], ['100', 'normal', false]]) {
    await scale.selectOption(percent);
    await page.waitForFunction(expected => document.documentElement.dataset.size === expected, size);
    assert.notEqual(await motionSetting.isChecked(), calm);
    await motionSetting.click();
    for (const panel of [page, tray, approval]) {
      await panel.waitForFunction(([size, calm]) => {
        const actual = document.documentElement.dataset;
        return actual.size === size && actual.calm === String(calm);
      }, [size, calm], { polling: 100 });
    }
    if (calm) {
      await page.locator('.motion-demo button').press('Enter');
      await checkStillPreview(page);
    }
  }
  console.log('Startup toggle, font size and reduced motion reached the expected windows');
  const notify = !await notification.isChecked();
  // The host owns the checked value. Wait for the committed snapshot after clicking.
  await notification.click();
  await page.waitForFunction(expected => {
    const control = [...document.querySelectorAll('main [data-settings-form] input[type=checkbox]')].at(-1);
    return control && !control.disabled && control.checked === expected;
  }, notify);
  assert.equal(JSON.parse(await readFile(prefsFile, 'utf8')).notifyFailure, notify);
  await page.locator('.pref-nav a[href^="#/settings/data"]').click();
  await page.locator('[data-profile]').waitFor();
  await page.locator('[data-desktop-updates]').waitFor();
  await captureNative(page, locale, 'advanced');
  assert.equal(await page.locator('[data-desktop-updates] button').count(), 0);
  const update = await page.evaluate(project => window.__TAURI_INTERNALS__.invoke('act', {
    action: { type: 'updates', op: 'check', project },
  }), id);
  assert.ok(['update_blocked','update_unconfigured'].includes(update.reason.code));
  await writeFile(prefsFile, JSON.stringify({ ...saved, modifiedEnter: previous === 'modified' }));
  await page.locator('a[href^="#/settings/general"]').first().click();
  await page.waitForFunction(value => document.querySelector('main [data-settings-form] select')?.value === value, previous);
  console.log('Settings loaded. File and UI edits used the same defaults.');
  await page.locator('.pref-back').click();
  await page.locator('a[href^="#/monitor"]').click();
  await page.locator('a[href^="#/monitor/delivery"]').click();
  await page.locator('main.evidence-page[role=status]').waitFor();
  assert.equal(await page.locator('main.evidence-page button').count(), 0);
  await page.locator('.side-tabs a[aria-keyshortcuts="Control+N"]').click();
  await item.waitFor();
  console.log('Real monitor and delivery showed an empty history without sample tasks or file controls');
  await checkPreview(page, id, tray, pid);
  // The remove button is revealed on row hover or keyboard focus.
  await page.locator('.side-project > button[aria-expanded]').focus();
  await page.getByRole('button', { name: locale === 'en' ? 'Remove recent-folder from recent projects' : '从最近项目中移除 recent-folder' }).click();
  await item.waitFor({ state: 'detached' });
  assert.deepEqual(JSON.parse(await readFile(file, 'utf8')), []);
  await access(project);
  console.log('Read and removed a real recent project in a temporary profile');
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
  await page.locator('main [role=status]:not(:empty)').waitFor({ state: 'attached' });
  const actual = await page.evaluate(() => ({
    lang: document.documentElement.lang, title: document.title, system: navigator.language,
    status: document.querySelector('[role=status]').textContent,
    orbit: document.querySelector('#orbit').getAttribute('src'),
    calm: document.documentElement.dataset.calm,
  }));
  const expected = relaunch || /^en(-|$)/i.test(actual.system) ? 'en' : 'zh-CN';
  const label = expected === 'en' ? 'Startup animation' : '开机动画';
  assert.equal(actual.lang, expected);
  assert.equal(actual.status, expected === 'en' ? 'Loading your local workspace…' : '正在载入本地工作区…');
  assert.match(actual.orbit, actual.calm === 'true' ? /atom[-.]/ : /core-orbit[-.]/);
  assert.equal(actual.title, 'iEvolve · ' + label);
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
    bool foundApproval = false, foundTray = string.IsNullOrEmpty(tray);
    EnumWindows(delegate(IntPtr hwnd, IntPtr param) {
      uint pid;
      GetWindowThreadProcessId(hwnd, out pid);
      if (pid != target) return true;
      var title = new StringBuilder(256);
      GetWindowText(hwnd, title, 256);
      if (title.ToString() == approval) foundApproval = IsWindowVisible(hwnd) == visible;
      if (!string.IsNullOrEmpty(tray) && title.ToString() == tray) foundTray = !IsWindowVisible(hwnd);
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
  const empty = english ? 'No pending approvals' : '没有待审批的请求';
  const approvalTitle = 'iEvolve · ' + (english ? 'Approval request' : '请求审批');
  const trayTitle = 'iEvolve · ' + (english ? 'Task progress' : '任务进度');
  for (const page of [approval, tray]) {
    await page.locator('html[lang="' + locale + '"]').waitFor({ state: 'attached' });
  }
  await approval.getByRole('heading', { name: empty, exact: true }).waitFor();
  await tray.getByText(english ? 'No tasks waiting or running' : '没有等待或正在进行的任务', { exact: true }).waitFor();
  assert.equal(await tray.locator('.tray-task').count(), 0);
  await tray.getByRole('button', { name: english ? 'Quit' : '退出', exact: true }).waitFor();
  assert.equal(await approval.title(), approvalTitle);
  assert.equal(await tray.title(), trayTitle);
  nativePanelState(pid, approvalTitle, trayTitle, visible);
  console.log(locale, 'approval visible:', visible, 'tray hidden, panel labels and pending requests synchronized');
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
  await checkLocale(page, locale);
  await toggle(english ? 'Restore' : '还原');
  await controls.getByRole('button', { name: english ? 'Maximize' : '最大化' }).waitFor();
  assert.equal(await maximized(), false);
  assert.deepEqual(await dimensions(), before);
}

async function run(profile, locale) {
  const relaunch = locale === 'en';
  const existing = installed
    ? powershell('(Get-Process -Name ievolve-app -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $env:TEST_EXE }).Id; exit 0', { TEST_EXE: exe })
    : powershell(`(Get-Process -Name ${app} -ErrorAction SilentlyContinue).Id; exit 0`);
  assert.equal(existing, '',
    `Close ${app} first. A second launch would activate the existing instance.`);
  if (relaunch) await rm(join(profile, 'EBWebView', 'DevToolsActivePort'), { force: true });
  const netlog = join(profile, 'network-' + locale + '.json');
  const started = performance.now();
  const child = spawn(exe, [], {
    windowsHide: true,
    env: {
      ...process.env,
      USERNAME: sidebarUser,
      IEVOLVE_HOME: join(profile, 'home', '.ievolve'),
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
    await main.locator('main[data-ready] .language-compact').waitFor();
    const status = await main.evaluate(async () => (await document.fonts.ready).status);
    const readyMs = Math.round(performance.now() - started);
    assert.equal(status, 'loaded', 'Initial home fonts were not ready');
    tray = await findWindow(context, 'tray');
    const approval = await findWindow(context, 'approval');
    await checkPermissions(main, 'main');
    await checkPermissions(approval, 'approval');
    await checkPermissions(tray, 'tray');
    console.log('Startup rendered the real project view with bundled fonts in', readyMs, 'ms');
    if (!splash.isClosed()) await splash.waitForEvent('close');
    if (!relaunch) {
      await main.locator('[data-setup-read]').waitFor();
      await captureNative(main, 'initial', 'setup');
      await main.locator('[data-setup-read]').click();
      await main.waitForFunction(() => location.hash.startsWith('#/settings/model'));
      await main.evaluate(() => { location.hash = '/setup?scene=access'; });
      await main.locator('main.access-setup').waitFor({timeout:45000});
      await main.locator('[data-setup-read]').click();
      console.log('Setup preserved read-only access until the user explicitly requests a change');
    }
    await main.locator('[data-setup]').waitFor({state:'detached'});
    const prefs = await main.evaluate(() => window.__TAURI_INTERNALS__.invoke('load_view', { request: { view: 'preferences' } }));
    assert.equal(prefs.data.values.startup, 'readOnly');
    if (relaunch) {
      assert.equal(await main.evaluate(() => localStorage.getItem('language')), 'en');
      console.log('English persisted across process relaunch');
    } else {
      await main.getByRole('radio', { name: '简体中文', exact: true }).check();
    }
    await checkLocale(main, locale);
    await checkPanels(child.pid, approval, tray, locale, false);
    await checkPolicy(main);
    await maximize(main, locale);
    await checkSidebarUser(main);
    await checkCatalog(main, profile, locale, tray, child.pid, approval);
    await main.evaluate(() => { location.hash = '/session/order?scene=unsafe'; });
    await main.getByRole('heading', { name: relaunch ? 'No projects yet' : '还没有项目' }).waitFor();
    assert.equal(await main.locator('.reply,.approval-card,.home-shortcuts').count(), 0);
    await checkReply(main);
    // A preview request may already have opened the approval window and
    // expired when the main window answered. Explicitly reopen the panel.
    await approval.evaluate(() => window.__TAURI_INTERNALS__.invoke('dismiss'));
    await main.evaluate(() => window.__TAURI_INTERNALS__.invoke('show_approval'));
    await checkPanels(child.pid, approval, tray, locale, true);
    const next = relaunch ? 'zh-CN' : 'en';
    await main.getByRole('radio', { name: relaunch ? '简体中文' : 'English', exact: true }).check();
    await checkLocale(main, next);
    await checkPanels(child.pid, approval, tray, next, true);
    await approval.getByRole('button', { name: relaunch ? '关闭' : 'Close', exact: true }).click();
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
  await mkdir(join(profile, 'home', '.ievolve'), { recursive: true });
  await run(profile, 'zh-CN');
  await run(profile, 'en');
} finally {
  assert.equal(dirname(profile), resolve(tmpdir()));
  await rm(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
}
