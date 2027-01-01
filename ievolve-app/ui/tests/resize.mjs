import assert from 'node:assert/strict';
import { accessibility } from './accessibility.mjs';

async function checkTitleBar(page) {
  const bar = page.locator('.titlebar');
  const box = await bar.boundingBox();
  const controls = await bar.locator('.win-controls').boundingBox();
  const header = page.locator('.workspace-header');
  const title = await header.locator('[aria-current=page]').boundingBox();
  assert.equal(controls.x + controls.width, box.x + box.width, 'Window controls must stay on the right');
  assert.equal(controls.y, box.y);
  assert.equal(box.height, 33);
  assert.equal((await header.boundingBox()).height, 47);
  assert.ok(title.y >= controls.y + controls.height, 'The workspace title has its own row');
  assert.equal(controls.height, box.height);
  assert.ok(title.x + title.width <= box.width);
  const brand = page.locator('.brand');
  if (await brand.count()) assert.equal((await brand.boundingBox()).height, 47);
}

export async function checkResizing(browser, origin) {
  const page = await browser.newPage({ locale: 'en', viewport: { width: 1100, height: 870 } });
  page.setDefaultTimeout(5000);
  const divider = page.getByRole('separator', { name: 'Resize sidebar' });
  const toggle = page.locator('[data-panel-toggle]');
  const inspector = page.locator('.session-panel, .session-inspector');
  const resize = (width, height) => page.setViewportSize({ width, height });
  async function expectWidth(value) {
    await page.locator(`.sidebar-divider[aria-valuenow="${value}"]`).waitFor();
    const box = await page.locator('.sidebar').boundingBox();
    assert.deepEqual(box, { x: 0, y: 33, width: value, height: page.viewportSize().height - 33 });
    assert.equal((await page.locator('.main').boundingBox()).x, value);
  }
  async function drag(to) {
    const box = await divider.boundingBox();
    await page.mouse.move(box.x + 2, 220);
    await page.mouse.down();
    await page.mouse.move(to, 275, { steps: 4 });
    await page.mouse.up();
  }
  try {
    await page.goto(origin + '/#/session/order');
    await inspector.waitFor();
    await expectWidth(240);
    const draft = page.locator('.chat-box textarea');
    await draft.fill('Unsent draft');
    await drag(274);
    await expectWidth(272);
    await drag(640);
    await expectWidth(384);
    await inspector.waitFor({ state: 'hidden' });
    await resize(1440, 600);
    await inspector.waitFor();
    await expectWidth(384);
    await resize(480, 600);
    await page.locator('[data-expand-sidebar]').waitFor();
    await divider.waitFor({ state: 'hidden' });
    await checkTitleBar(page);
    assert((await draft.boundingBox()).width > 380, 'Keep a readable composer when the sidebar becomes a drawer');
    await inspector.waitFor({ state: 'hidden' });
    await toggle.click();
    await inspector.waitFor();
    assert(await draft.isHidden());
    await toggle.click();
    await draft.waitFor();
    assert.equal(await draft.inputValue(), 'Unsent draft');
    await accessibility(page, 'compact conversation');
    await resize(1440, 900);
    await expectWidth(384);
    await checkTitleBar(page);
    await drag(65);
    await expectWidth(216);
    await divider.press('ArrowRight');
    await expectWidth(224);
    await page.getByRole('button', { name: 'Collapse sidebar' }).click();
    await page.getByRole('button', { name: 'Expand sidebar' }).click();
    await expectWidth(224);
    await page.reload();
    await expectWidth(224);
    await divider.dblclick();
    await expectWidth(240);
    await divider.press('ArrowRight');
    await expectWidth(248);
    await divider.press('Enter');
    await expectWidth(240);
    await page.goto(origin + '/#/session/tokio');
    const approval = page.locator('.conversation .approval-card');
    await approval.waitFor();
    await page.mouse.move(240, 220);
    await page.mouse.down();
    await page.mouse.move(360, 220);
    await expectWidth(360);
    await page.keyboard.press('Escape');
    await page.mouse.up();
    await expectWidth(240);
    await page.keyboard.press('Control+k');
    await page.locator('.library-picker input').waitFor();
    await page.keyboard.press('Escape');
    await page.locator('.library-picker input').waitFor({ state: 'hidden' });
    assert(await approval.isVisible(), 'Cancelling a resize or search must leave the approval pending');
    await resize(480, 600);
    const expand = page.locator('[data-expand-sidebar]');
    await expand.click();
    await page.locator('.sidebar-region[data-drawer]').waitFor();
    await page.keyboard.press('Control+Enter');
    assert(await approval.isVisible(), 'A shortcut in the drawer must not approve a hidden request');
    await page.locator('.sidebar-region[data-drawer] .side-foot a').click();
    await page.locator('.pref-window').waitFor();
    await expand.waitFor();
    await checkTitleBar(page);
    await expand.focus();
    await page.keyboard.press('Control+k');
    assert.equal(await page.locator('.sidebar-region[data-drawer]').count(), 0);
    await page.locator('.library-picker input').waitFor();
    await page.keyboard.press('Escape');
    await page.locator('.library-picker input').waitFor({ state: 'hidden' });
    assert(await expand.evaluate(el => document.activeElement === el));
    await expand.click();
    await page.locator('.sidebar-region[data-drawer]').waitFor();
    await page.keyboard.press('Escape');
    await expand.waitFor();
    assert(await expand.evaluate(el => document.activeElement === el));
    await page.goto(origin + '/#/');
    await page.locator('.home textarea').waitFor();
    await checkTitleBar(page);
    await resize(1440, 900);
    await expectWidth(240);
    await checkTitleBar(page);
    await page.goto(origin + '/#/monitor');
    await page.locator('.monitor-task').first().waitFor();
    for (const width of [880, 1024, 1320, 1750]) {
      await resize(width, 800);
      await page.waitForFunction(() => {
        const columns = document.querySelectorAll('.overview-head > span');
        return [...document.querySelector('.monitor-task').children].every((cell, index) => {
          const heading = columns[index];
          return !cell.clientWidth || !heading.clientWidth ||
            Math.abs(heading.getBoundingClientRect().x - cell.getBoundingClientRect().x) < 1;
        });
      });
    }
    console.log('Verified fixed sidebar steps, compact details, draft retention, saved width and monitor columns');
  } finally {
    await page.close();
  }
}
