import assert from 'node:assert/strict';
import { errors as errorScenes } from './scenes.mjs';

// Follow the actual tab order, including native radio groups and roving tab stops.
// Never move focus with a locator, even when the target starts outside the viewport.
export async function keyboard(browser, origin) {
  const context = await browser.newContext({ locale: 'zh-CN', viewport: { width: 1024, height: 680 } });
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

  try {
    await go('/');
    await activate(button('插入示例任务'));
    await reach(field('任务描述'));
    await visible('发送前确认');
    await press('Enter');
    await page.waitForURL('**/#/session/task-*');
    await page.locator('.reply').first().waitFor();

    await press('Control+k');
    await field('关键词').waitFor();
    assert(await focused(field('关键词')));
    await type('tokio');
    await link(/升级 tokio/);
    await visible('程序核对的事实');
    await visible('模型的解释');
    // Esc inside search must only close search, never reject the pending request.
    await press('Control+k');
    await field('关键词').waitFor();
    await press('Escape');
    await field('关键词').waitFor({ state: 'hidden' });
    await activate(button(/允许一次/));
    assert(await button(/允许一次/).isVisible(), 'Plain Enter must not grant approval');
    await press('Control+Enter');
    await visible('你允许了这一次下载，正在获取依赖。');
    await page.reload();
    await button(/允许一次/).waitFor();
    await press('Escape');
    await visible('你拒绝了下载，已停止，没有联网。');

    await go('/session/order');
    await activate(page.locator('button.diff-line').first());
    await reach(field('行内意见'));
    await type('补充边界条件');
    await activate(button('现在发给它'));
    await page.locator('.chat-user').filter({ hasText: '补充边界条件' }).waitFor();
    await reach(page.getByRole('tab', { name: '改动' }));
    await press('ArrowRight');
    await page.locator('pre[aria-label="终端输出"]').waitFor();
    await press('ArrowRight');
    await visible('完成标准');
    await press('End');
    assert(await focused(page.getByRole('tab', { name: '原始记录' })));
    await reach(field('追加消息'));
    await type('再检查一下');
    await press('Enter');
    await visible('再检查一下');
    await type('最后整理');
    await press('Tab');
    await page.locator('.chat-queue').filter({ hasText: '最后整理' }).waitFor();
    await press('Escape');
    await visible('已中断，保留已有对话。');

    await go('/session/export');
    await activate(button('优惠'));
    await activate(button('引用到对话'));
    await visible('已引用到对话');
    await go('/session/pay');
    await activate(button('看原始记录'));
    await activate(button('接着做'));
    await visible(/你换成了原生内核/);
    await go('/session/flag');
    await activate(button('先停着'));
    await button('先停着').waitFor({ state: 'hidden' });

    // Reset the sample tasks so the order timeline still has a running task.
    await page.reload();
    await link(/^监控/);
    await activate(button(/^正在做 订单消息加上优惠明细/));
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
    await link('交付');
    await activate(button('保留改动'));
    await visible('已保留这项改动。');
    await activate(button('移除改动'));
    await visible('已移除这项改动。');
    await link('几家对比');
    await activate(button('选用 Codex'));
    await visible(/已移出待决定列表/);

    await link('管理');
    const memories = page.locator('.memory-plot').getByRole('radio');
    const selected = page.getByRole('radio', { checked: true });
    await reach(selected);
    const previous = await selected.getAttribute('aria-label');
    await press('ArrowRight');
    assert.notEqual(await selected.getAttribute('aria-label'), previous);
    await press('ArrowLeft');
    assert.equal(await selected.getAttribute('aria-label'), previous);
    await activate(button('编辑记忆'));
    await reach(field('记忆内容'));
    await press('Control+a');
    await type('仅在这个项目检查边界条件');
    await activate(button('保存修改'));
    await visible('已保存修改');
    await activate(button('置顶'));
    await activate(button('确认置顶'));
    await button('取消置顶').waitFor();
    const before = await memories.count();
    await activate(button('删干净'));
    await activate(button('永久删除'));
    await visible('已永久删除这条记忆和来历');
    assert.equal(await memories.count(), before - 1);

    await link('能力包');
    await activate(button(/退款金额复核/));
    await activate(button('启用能力包'));
    await button('停用能力包').waitFor();
    await link('执行器');
    await activate(button('先跑一次小任务'));
    await button('切换到新版本').waitFor();
    await link('MCP 服务');
    await activate(page.getByRole('checkbox', { name: /DATABASE_URL/ }), 'Space');
    await activate(button('允许启动'));
    await visible('已启动');
    await link('技能');
    await activate(button('review'));
    await activate(button('查看示例内容'));
    await button('收起示例').waitFor();
    await link('授权和外发');
    await activate(button('看是哪些'));
    await visible(/metrics\.example\.org/);
    await activate(button('收回 api.openai.com'));
    await activate(button('确认收回'));
    await visible('代码会发给 1 家厂商');

    await link('设置');
    for (const [tab, name] of [
      ['常用', '显示快捷键提示'], ['这个项目', '核对原有测试'],
      ['学习和记忆', '新记忆先让我看'], ['数据和更新', '有新版本时提醒'],
      ['外观和通知', '减少动画'],
    ]) {
      await link(tab);
      const toggle = page.getByRole('switch', { name, exact: true });
      await reach(toggle);
      const previous = await toggle.isChecked();
      await press('Space');
      assert.equal(await toggle.isChecked(), !previous);
    }
    await activate(button('浅色'));
    await activate(button('大'));
    await page.locator('html[data-theme="light"][data-size="large"][data-calm="true"]').waitFor();
    await link('模型');
    await reach(page.getByRole('radio', { checked: true }));
    await press('ArrowDown');
    await visible('10 个小任务，做成了 5 个');
    await activate(button(/重测/));
    await visible('刚刚重测（示例）');
    await link('常用');
    await link('查看首次启动检查');
    await visible('该拦的都拦住了');
    await activate(button('开始'));
    await field('任务描述').waitFor();
    await go('/setup?scene=sandbox');
    await activate(button('再检查一次'));
    await visible(/复查仍未通过/);
    await activate(button('先这样用'));
    await visible('只读模式');
    await go('/setup?scene=sandbox');
    await activate(button('用 WSL2'));
    await activate(button('退出只读并开始'));
    await field('任务描述').waitFor();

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
        await changed.filter({ hasText: '示例结果' }).waitFor();
      }
    }

    // Exercise the standalone web entries using the same viewport as the two windows.
    await page.setViewportSize({ width: 400, height: 620 });
    await page.goto(origin + '/tray.html');
    await activate(button(/升级 tokio/));
    await page.waitForURL('**/approval.html');
    await page.setViewportSize({ width: 640, height: 620 });
    await reach(button(/允许一次/));
    await press('Control+Enter');
    await page.waitForURL('**/index.html');
  } finally {
    await context.close();
  }
  assert.deepEqual(errors, []);
}
