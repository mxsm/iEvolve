import assert from 'node:assert/strict';
import { checkStillPreview } from './display.mjs';
import { errors as errorScenes } from './scenes.mjs';

// Follow the actual tab order, including native radio groups and roving tab stops.
// Never move focus with a locator, even when the target starts outside the viewport.
export async function keyboard(browser, origin, display = { width: 1024, height: 680, scale: 1 }) {
  for (const locale of ['en-US', 'zh-CN']) {
    await walkthrough(browser, origin, locale, display);
    console.log('Keyboard walkthrough passed in ' + locale);
  }
}

async function walkthrough(browser, origin, locale, { width, height, scale }) {
  // Keep expectations independent of the app's own translation resources.
  const label = (zh, en) => locale === 'zh-CN' ? zh : en;
  const context = await browser.newContext({ locale, viewport: { width, height }, deviceScaleFactor: scale });
  const page = await context.newPage();
  page.setDefaultTimeout(5000);
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  const press = key => page.keyboard.press(key);
  const type = text => page.keyboard.insertText(text);
  const go = path => page.goto(origin + '/#' + path);
  const button = name => page.getByRole('button', { name, exact: true });
  const field = name => page.getByRole('textbox', { name, exact: true });
  const visible = text => page.getByText(text, { exact: true }).first().waitFor();
  const focused = target => target.evaluate(el => el === document.activeElement);
  async function reach(target) {
    await target.waitFor();
    const control = await target.elementHandle();
    for (let step = 0; step < 100; step++) {
      if (await focused(control)) return;
      await press('Tab');
    }
    assert.fail('Cannot tab to ' + target + ' on ' + page.url());
  }
  async function activate(target, key = 'Enter') {
    await reach(target);
    await press(key);
  }
  const link = name => activate(page.getByRole('link', { name, exact: true }));
  const language = label('zh-CN', 'en');
  const system = label('跟随系统', 'System');

  async function cycleLanguages() {
    const checked = name => page.getByRole('radio', { name, checked: true, exact: true });
    await reach(checked(system));
    for (const [name, lang] of [['简体中文', 'zh-CN'], ['English', 'en'], [system, language]]) {
      await press('ArrowRight');
      await page.locator(`html[lang="${lang}"]`).waitFor();
      await page.getByRole('radiogroup', { name: lang === 'en' ? 'Display language' : '界面语言' }).waitFor();
      assert(await focused(checked(name)), 'The active language must keep keyboard focus');
    }
  }

  try {
    await go('/');
    await page.locator(`html[lang="${language}"]`).waitFor();
    const target = page.locator('.home h1').getByRole('button', { name: 'shop-core' });
    await activate(target);
    await page.getByRole('menuitemradio', { name: 'shop-core', checked: true }).waitFor();
    await press('Escape');
    assert(await focused(target), 'Project selection should return focus to the heading');
    await activate(button(label('快捷任务', 'Task shortcuts')));
    await activate(page.getByRole('menuitem', { name: label('插入示例任务', 'Insert sample task') }));
    await reach(field(label('任务描述', 'Task description')));
    await visible(label('发送前确认', 'Review before sending'));
    await press('Enter');
    await page.waitForURL('**/#/session/task-*');
    await page.locator('.reply').first().waitFor();

    await press('Control+k');
    const search = page.getByRole('combobox', { name: label('关键词', 'Keywords') });
    await search.waitFor();
    assert(await focused(search));
    await type('tokio');
    await page.getByRole('option', { name: label(/升级 tokio/, /Upgrade tokio/), selected: true }).waitFor();
    await press('Enter');
    await visible(label('程序核对的事实', 'Verified facts'));
    await visible(label('模型的解释', 'Model’s explanation'));
    // Esc inside search must only close search, never reject the pending request.
    await press('Control+k');
    await search.waitFor();
    await press('Escape');
    await search.waitFor({ state: 'hidden' });
    await activate(button(label(/允许一次/, /Allow once/)));
    assert(await button(label(/允许一次/, /Allow once/)).isVisible(), 'Plain Enter must not grant approval');
    await press('Control+Enter');
    await visible(label('你允许了这一次下载，正在获取依赖。', 'You allowed this download once. Fetching dependencies.'));
    await page.reload();
    await button(label(/允许一次/, /Allow once/)).waitFor();
    await press('Escape');
    await visible(label('你拒绝了下载，已停止，没有联网。', 'You denied the download. Stopped without connecting.'));

    await press('Control+k');
    await search.waitFor();
    assert(await focused(search));
    await type('shop');
    await activate(page.getByRole('dialog').getByRole('button', { name: label('全部会话', 'All sessions') }));
    const historySearch = page.getByRole('searchbox');
    await historySearch.waitFor();
    assert.equal(await historySearch.inputValue(), 'shop');
    await reach(historySearch);
    await press('Control+a');
    await type('login');
    await activate(page.locator('.history-list tbody a'));
    await page.waitForURL('**/#/session/login');
    await activate(page.locator('.project-chooser'));
    const projectSearch = page.getByRole('dialog').getByRole('combobox');
    await projectSearch.waitFor();
    assert(await focused(projectSearch));
    await type('shop-');
    await press('ArrowDown');
    await press('Enter');
    await page.waitForURL('**/#/?project=shop-admin');

    await go('/session/order');
    await page.locator('main.with-aside[data-ready]').waitFor();
    await press('Control+b');
    await page.locator('.sidebar-region').waitFor({ state: 'hidden' });
    await press('Control+b');
    await page.locator('.sidebar-region').waitFor();
    await press('Control+Backquote');
    await page.getByRole('tab', { name: label('终端', 'Terminal'), selected: true }).waitFor();
    await press('F1');
    await page.locator('.shortcut-page').waitFor();
    const searchBinding = page.locator('.key-line button').nth(1);
    await activate(searchBinding);
    const dialog = page.locator('.key-dialog');
    await dialog.waitFor();
    await press('Control+n');
    assert(await dialog.locator('button.primary').isDisabled(), 'A conflict cannot replace another action');
    await press('Control+Shift+j');
    await press('Enter');
    await dialog.waitFor({ state: 'hidden' });
    assert(await focused(searchBinding));
    await press('Control+Shift+j');
    await search.waitFor();
    await press('Escape');
    await activate(button(label('恢复默认快捷键', 'Restore default shortcuts')));
    await press('Control+k');
    await search.waitFor();
    await press('Escape');
    await go('/session/order');

    await activate(page.locator('.inspector-all'));
    await activate(page.locator('button.diff-line').first());
    await reach(field(label('行内意见', 'Inline comment')));
    await type(label('补充边界条件', 'Add an edge case'));
    await activate(page.locator('.line-comment').getByRole('button', { name: label('现在发给它', 'Send now'), exact: true }));
    await page.locator('.chat-user').filter({ hasText: label('补充边界条件', 'Add an edge case') }).waitFor();
    await reach(page.getByRole('tab', { name: label('变更', 'Changes') }));
    await press('ArrowRight');
    await page.locator('pre').and(page.getByLabel(label('终端输出', 'Terminal output'), { exact: true })).waitFor();
    await press('ArrowRight');
    assert(await focused(page.getByRole('tab', { name: label('文件', 'Files') })));
    await page.locator('.source-line').first().waitFor();
    await press('ArrowRight');
    await visible(label('完成标准', 'Acceptance criteria'));
    await press('End');
    assert(await focused(page.getByRole('tab', { name: label('原始记录', 'Raw log') })));
    await reach(field(label('追加消息', 'Follow-up message')));
    await type(label('再检查一下', 'Check again'));
    await press('Enter');
    await visible(label('再检查一下', 'Check again'));
    await type(label('最后整理', 'Finish up'));
    await press('Tab');
    await page.locator('.chat-queue').filter({ hasText: label('最后整理', 'Finish up') }).waitFor();
    await press('Escape');
    const keepRunning = button(label('继续运行', 'Keep running'));
    assert(await focused(keepRunning), 'Stopping should focus the non-destructive choice');
    await press('Escape');
    await page.locator('.chat-queue').filter({ hasText: label('最后整理', 'Finish up') }).waitFor();
    await press('Escape');
    await activate(button(label('停止任务', 'Stop task')));
    await visible(label('已中断，保留已有对话。', 'Interrupted. Conversation history kept.'));

    await go('/session/export');
    await activate(button(label('优惠', 'Discount')));
    await activate(button(label('引用到对话', 'Add to chat')));
    await visible(label('已引用到对话', 'Added to the chat'));
    await go('/session/pay');
    await activate(button(label('看原始记录', 'View raw log')));
    await activate(button(label('接着做', 'Continue')));
    await visible(label(/你换成了原生内核/, /You switched to the native kernel/));
    await go('/session/flag');
    await activate(button(label('先停着', 'Pause here')));
    await button(label('先停着', 'Pause here')).waitFor({ state: 'hidden' });

    // Reset the sample tasks so the order timeline still has a running task.
    await page.reload();
    await activate(page.locator('.side-tabs button[aria-expanded=false]'));
    await link(label(/^任务监控/, /^Monitor/));
    await activate(button(label(/^正在做 订单消息加上优惠明细/, /^Running Add discount details to order messages/)));
    const points = page.locator('.timeline-point');
    await page.locator('.timeline-point:focus').waitFor();
    assert(await focused(points.first()));
    await press('End');
    assert(await focused(points.last()));
    await press('Home');
    const pointCount = await points.count();
    for (let i = 1; i < pointCount; i++) {
      await press('ArrowRight');
      assert(await focused(points.nth(i)));
    }
    await link(label('子任务', 'Subtasks'));
    const reader = page.locator('.reader-item summary').first();
    await activate(reader);
    await page.locator('.reader-item[open] .reader-usage').waitFor();
    await press('Enter');
    assert.equal(await page.locator('.reader-item[open]').count(), 0);
    await link(label('交付记录', 'Delivery'));
    await activate(button(label('保留改动', 'Keep change')));
    await visible(label('已保留这项改动。', 'Change kept.'));
    await activate(button(label('移除改动', 'Remove change')));
    await visible(label('已移除这项改动。', 'Change removed.'));
    await link(label('执行器对比', 'Compare results'));
    await activate(button(label('选用 Codex', 'Choose Codex')));
    await visible(label(/已移出待决定列表/, /no longer awaiting a decision/));

    await link(label('项目记忆', 'Project memory'));
    await link(label('待审阅', 'To review'));
    await page.locator('.memory-proposals article').first().waitFor();
    await link(label('已确认', 'Confirmed'));
    const memories = page.locator('.memory-plot').getByRole('radio');
    const selected = page.getByRole('radio', { checked: true });
    await reach(selected);
    const previous = await selected.getAttribute('aria-label');
    await press('ArrowRight');
    assert.notEqual(await selected.getAttribute('aria-label'), previous);
    await press('ArrowLeft');
    assert.equal(await selected.getAttribute('aria-label'), previous);
    await activate(button(label('编辑记忆', 'Edit memory')));
    await reach(field(label('记忆内容', 'Memory text')));
    await press('Control+a');
    await type(label('仅在这个项目检查边界条件', 'Check edge cases only in this project'));
    await activate(button(label('保存修改', 'Save changes')));
    await visible(label('已保存修改', 'Changes saved'));
    await activate(button(label('置顶', 'Pin')));
    await activate(button(label('确认置顶', 'Confirm pin')));
    await button(label('取消置顶', 'Unpin')).waitFor();
    const before = await memories.count();
    await activate(button(label('删干净', 'Delete')));
    await activate(button(label('永久删除', 'Delete permanently')));
    await visible(label('已永久删除这条记忆和来历', 'Memory and history permanently deleted'));
    assert.equal(await memories.count(), before - 1);

    await link(label('能力包', 'Capability packs'));
    await activate(button(label(/退款金额复核/, /Refund amount review/)));
    await activate(button(label('启用能力包', 'Enable pack')));
    await button(label('停用能力包', 'Disable pack')).waitFor();
    await link(label('工具与权限', 'Tools & permissions'));
    await link(label('执行器', 'Executors'));
    await activate(button(label('先跑一次小任务', 'Run trial task')));
    await button(label('切换到新版本', 'Switch versions')).waitFor();
    await link(label('MCP 服务', 'MCP services'));
    await activate(page.getByRole('checkbox', { name: /DATABASE_URL/ }), 'Space');
    await activate(button(label('允许启动', 'Allow startup')));
    await visible(label('已启动', 'Running'));
    await link(label('技能', 'Skills'));
    await activate(button('review'));
    await activate(button(label('查看示例内容', 'View example')));
    await button(label('收起示例', 'Hide example')).waitFor();
    await link(label('授权和外发', 'Permissions & sharing'));
    await activate(button(label('看是哪些', 'Show hosts')));
    await visible(/metrics\.example\.org/);
    await activate(button(label('收回 api.openai.com', 'Revoke api.openai.com')));
    await activate(button(label('确认收回', 'Confirm revocation')));
    await visible(label('代码会发给 1 家厂商', '1 provider can receive code'));

    await press('Control+b');
    await link(label('设置', 'Settings'));
    await cycleLanguages();
    for (const [tab, name] of [
      [label('常用', 'General'), label('显示快捷键提示', 'Show keyboard shortcuts')],
      [label('项目设置', 'Project settings'), label('核对原有测试', 'Verify existing tests')],
      [label('学习和记忆', 'Learning & memory'), label('新记忆先让我看', 'Review new memories first')],
      [label('数据和更新', 'Data & updates'), label('有新版本时提醒', 'Notify me about new versions')],
      [label('外观和通知', 'Appearance & notifications'), label('减少动画', 'Reduce motion')],
    ]) {
      await link(tab);
      const toggle = page.getByRole('switch', { name, exact: true });
      await reach(toggle);
      const previous = await toggle.isChecked();
      await press('Space');
      assert.equal(await toggle.isChecked(), !previous);
    }
    await activate(button(label('浅色', 'Light')));
    await activate(button(label('大', 'Large')));
    await page.locator('html[data-theme="light"][data-size="large"][data-calm="true"]').waitFor();
    await activate(button(label('预览动态效果', 'Preview motion')));
    await checkStillPreview(page);
    await link(label('模型与服务', 'Models and services'));
    await reach(page.getByRole('radio', { checked: true }));
    await press('ArrowDown');
    await visible(label('10 个小任务，做成了 5 个', 'Passed 5 of 10 tasks'));
    await activate(button(label(/重测/, /Retest/)));
    await visible(label('刚刚重测（示例）', 'Retested just now (demo)'));
    await link(label('常用', 'General'));
    await link(label('查看工作区设置', 'View workspace setup'));
    await visible(label('设置本地工作区', 'Set up your workspace'));
    await cycleLanguages();
    await activate(button(label('开始', 'Start')));
    await field(label('任务描述', 'Task description')).waitFor();
    await go('/setup');
    await cycleLanguages();
    await activate(button(label('本地只读会话', 'Use read-only mode')));
    await visible(label('只读模式', 'Read-only mode'));
    await go('/setup');
    await activate(button(label('退出只读并开始', 'Leave read-only mode and start')));
    await field(label('任务描述', 'Task description')).waitFor();

    // Use the in-context error cards, including the ones inside a scrolling log.
    for (const [id, path] of Object.entries(errorScenes)) {
      await go(path + '?scene=' + id);
      const card = page.locator('[data-error="' + id + '"]');
      await card.getByRole('button').first().waitFor();
      const result = card.getByRole('status', { includeHidden: true });
      for (const choice of await card.getByRole('button').all()) {
        const previous = await result.textContent();
        await activate(choice);
        const changed = previous ? result.filter({ hasNotText: previous }) : result;
        await changed.filter({ hasText: label('示例结果', 'Sample result') }).waitFor();
      }
    }

    // Exercise the standalone web entries using the same viewport as the two windows.
    await page.setViewportSize({ width: 400, height: 620 });
    await page.goto(origin + '/tray.html');
    await reach(button(label('收起托盘', 'Hide tray panel')));
    await activate(button(label(/升级 tokio/, /Upgrade tokio/)));
    await page.waitForURL('**/approval.html');
    await page.setViewportSize({ width: 640, height: 620 });
    await visible(label('程序核对的事实', 'Verified facts'));
    await visible(label('模型的解释', 'Model’s explanation'));
    const allow = button(label(/允许一次/, /Allow once/));
    await activate(allow);
    assert(await focused(allow), 'Plain Enter must not answer the standalone approval');
    await press('Control+Enter');
    await page.waitForURL('**/index.html');
    await page.goto(origin + '/approval.html');
    await reach(button(label(/拒绝 Esc/, /Deny Esc/)));
    await press('Escape');
    await page.waitForURL('**/index.html');
  } catch (error) {
    throw new Error(`Keyboard walkthrough failed in ${locale} on ${page.url()}`, { cause: error });
  } finally {
    await context.close();
  }
  assert.deepEqual(errors, []);
}
