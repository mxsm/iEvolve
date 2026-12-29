import assert from 'node:assert/strict';
import { errors } from './scenes.mjs';
import { measure } from './performance.mjs';

const hostile = '<script>alert(1)</script><form><button>测试按钮</button></form>';

// Each route must display its own content. Hash changes alone do not prove the
// page or its dynamically loaded modules and data reached the screen.
const screens = [
  ['/', '你想让我们在 shop-core 中构建什么？', 'What would you like to build in shop-core?'],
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
  ['/?scene=slow', '你想让我们在 shop-core 中构建什么？', 'What would you like to build in shop-core?'],
];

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
      await page.locator('.session-tools .workspace-tools').waitFor();
    }
  };
  for (const [route, zh, en] of screens) {
    const expected = english ? en : zh;
    await go(route);
    if (route === '/' || route === '/?scene=slow') {
      const question = page.locator('.home').getByRole('heading', { level: 1 });
      await question.waitFor();
      assert.equal(await question.textContent(), expected);
      await question.getByRole('button', { name: 'shop-core', exact: true }).waitFor();
      await page.locator('.home textarea').and(page.getByRole('textbox', { name: english ? 'Task description' : '任务描述' })).waitFor();
    } else {
      await page.locator('main').getByText(expected, { exact: true }).first().waitFor();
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

// Keep the example scenarios, failure cards and virtualized scroll checks in
// development. The release webview cannot load this data.
export async function checkSamples(browser, origin) {
  for (const locale of ['zh-CN', 'en']) {
    const context = await browser.newContext({ locale });
    try {
      const page = await context.newPage();
      const failures = [];
      context.on('weberror', event => failures.push(event.error().message));
      context.on('dialog', async dialog => { failures.push(dialog.message()); await dialog.dismiss(); });
      page.setDefaultTimeout(8000);
      const start = performance.now();
      await page.goto(origin + '/');
      await page.locator('.home-shortcuts').waitFor();
      await page.evaluate(() => document.fonts.ready);
      await measure(page, performance.now() - start);
      await checkPages(page, locale);
      const english = locale === 'en';
      const task = english ? 'Upgrade tokio' : '升级 tokio 到新版本';
      const heading = english ? 'Verified facts' : '程序核对的事实';
      const approval = await context.newPage();
      await approval.goto(origin + '/approval.html');
      await approval.getByRole('heading', { name: task, exact: true }).waitFor();
      await approval.getByText(heading, { exact: true }).waitFor();
      const tray = await context.newPage();
      await tray.goto(origin + '/tray.html');
      await tray.locator('.tray-task').getByText(task, { exact: true }).waitFor();
      await tray.getByRole('button', { name: english ? 'Quit' : '退出', exact: true }).waitFor();
      assert.deepEqual(failures, []);
    } finally {
      await context.close();
    }
  }
}
