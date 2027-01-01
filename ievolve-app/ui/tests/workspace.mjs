import assert from 'node:assert/strict';

export async function checkWorkspace(browser, origin) {
  // The Windows reference is 3822 by 2074 physical pixels, with the taskbar excluded.
  const page = await browser.newPage({ locale:'zh-CN', colorScheme:'dark',
    viewport:{width:2548,height:1383}, deviceScaleFactor:1.5 });
  page.setDefaultTimeout(7500);
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  try {
    await page.goto(origin + '/#/session/order?scene=desktop');
    const box = page.locator('.chat-box');
    await box.waitFor();
    await page.evaluate(() => document.fonts.ready);
    const metrics = await page.evaluate(() => ['.titlebar','#sidebar','.session-inspector','.chat-box'].map(s => {
      const r = document.querySelector(s).getBoundingClientRect();
      return [r.x, r.y, r.width, r.height].map(x => Math.round(x * devicePixelRatio));
    }));
    const [bar, side, right, input] = metrics;
    assert.ok(Math.abs(bar[3]-50) <= 1 && Math.abs(side[2]-613) <= 2 && Math.abs(right[0]-3121) <= 3, JSON.stringify(metrics));
    assert.ok(Math.abs(input[0]-1316) <= 3 && Math.abs(input[2]-1104) <= 2 && Math.abs(input[3]-147) <= 3, JSON.stringify(input));
    const activeAnimations = () => page.evaluate(() => document.getAnimations().map(a => a.animationName));
    const active = await activeAnimations();
    assert.ok(active.includes('turn-ring') && active.includes('turn-shine'));
    await page.emulateMedia({reducedMotion:'reduce'});
    await page.waitForFunction(() => !document.getAnimations().some(a => /^turn-/.test(a.animationName)));
    await page.emulateMedia({reducedMotion:'no-preference'});
    const disclosure = page.locator('.chat-edits > button').first();
    await disclosure.click();
    assert.equal(await disclosure.getAttribute('aria-expanded'), 'true');
    await disclosure.click();
    await box.locator('textarea').fill('Draft');
    await page.keyboard.press('Control+t');
    const address = page.locator('.browser-url input');
    await address.waitFor();
    assert.equal(await address.evaluate(el => el === document.activeElement),true);
    assert.equal(await page.locator('.session-inspector').isVisible(),false);
    const split = page.locator('.side-browser');
    const previous = await split.boundingBox();
    await page.locator('.browser-grip').press('ArrowLeft');
    assert.ok((await split.boundingBox()).width > previous.width);
    await page.keyboard.press('Control+l');
    await address.fill('file:///test.html');
    await address.press('Enter');
    await page.locator('.browser-empty').filter({hasText:'HTTP'}).waitFor();
    await page.keyboard.press('Control+w');
    await page.locator('.summary-body').waitFor();
    assert.equal(await box.locator('textarea').inputValue(),'Draft');
    await page.locator('.inspector-head button').last().click();
    await page.locator('.session-inspector').waitFor({state:'hidden'});
    await page.locator('[data-panel-toggle]').click();
    await page.locator('.summary-body').waitFor();
    const current = page.locator('.thread-link a[aria-current]');
    await current.click({button:'right'});
    await page.locator('dialog [data-rename]').click();
    await page.locator('.thread-dialog input').fill('Review order changes');
    await page.keyboard.press('Enter');
    await page.locator('.workspace-title bdi').first().filter({hasText:'Review order changes'}).waitFor();
    await page.keyboard.press('Control+Alt+p');
    await page.waitForFunction(() => JSON.parse(localStorage.getItem('chatList.v1')).order.pinned);
    await page.keyboard.press('Control+Alt+r');
    await page.locator('.thread-dialog input').waitFor();
    await page.keyboard.press('Escape');
    await page.locator('.thread-dialog').waitFor({state:'hidden'});
    const atBottom = () => page.waitForFunction(() => {
      const log = document.querySelector('.chat-log');
      return log.scrollHeight - log.clientHeight - log.scrollTop < 32;
    });
    await page.locator('.chat-log').evaluate(log => { log.scrollTop = log.scrollHeight; });
    await atBottom();
    for (const value of [110,125,150,175,200,100]) {
      await page.keyboard.press(value === 100 ? 'Control+0' : 'Control+=');
      await page.waitForFunction(v => (Number(document.documentElement.style.zoom)||1)*100 - v < .01 &&
        (Number(document.documentElement.style.zoom)||1)*100 - v > -.01, value);
      await atBottom();
      const rect = await box.boundingBox();
      assert.ok(rect.y+rect.height <= 1384 && rect.x+rect.width <= 2549, JSON.stringify(rect));
    }
    await page.locator('.side-tabs a[href^="#/settings/profile"]').click();
    await page.locator('.range-buttons button').last().click();
    assert.equal(await page.locator('.stats-body i').count(),90);
    await page.locator('.pref-back').click();
    await box.waitFor();
    assert.equal(await box.locator('textarea').inputValue(),'Draft');
    await page.keyboard.press('Control+Shift+p');
    await page.locator('.library-picker input').fill('插件');
    await page.keyboard.press('Enter');
    await page.locator('.desktop-plugins').waitFor();
    for (const path of ['spaces','reviews','plugins']) {
      await page.locator('.side-tabs a[href^="#/'+path+'"]').click();
      await page.locator('.app[data-screen="/'+path+'"] .desktop-destination h1').waitFor();
      assert.equal(await page.locator('.app').getAttribute('data-screen'),'/'+path);
    }
    await page.goto(origin + '/#/session/order?scene=long');
    await page.locator('.chat-entry[data-index]').first().waitFor();
    await page.keyboard.press('Control+f');
    await page.locator('.thread-find input').fill('第 271 条消息');
    await page.locator('.chat-entry[data-match]').filter({hasText:'第 271 条消息'}).waitFor();
    await page.keyboard.press('Escape');
    await page.locator('.thread-find').waitFor({state:'hidden'});
    await page.goto(origin + '/#/session/order?scene=thinking');
    await page.locator('.run-status[data-phase=active] h2').filter({hasText:'正在思考'}).waitFor();
    assert.deepEqual(errors,[]);
    console.log('Verified reference geometry at 150%, motion, menus, zoom, drafts, profile and navigation');
  } finally {
    await page.close();
  }
}
