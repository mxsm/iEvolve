import assert from 'node:assert/strict';

const labels = {
  'zh-CN': {
    heading: '常用', group: '界面语言', system: '跟随系统', hints: '显示快捷键提示',
    sidebar: '侧栏', settings: '设置', expand: '展开侧栏', collapse: '收起侧栏', sample: '示例数据', close: '关闭',
  },
  en: {
    heading: 'General', group: 'Display language', system: 'System', hints: 'Show keyboard shortcuts',
    sidebar: 'Sidebar', settings: 'Settings', expand: 'Expand sidebar', collapse: 'Collapse sidebar', sample: 'Sample data', close: 'Close',
  },
};

export async function checkView(page, locale, choice) {
  const text = labels[locale];
  await page.locator('html[lang="' + locale + '"]').waitFor({ state: 'attached' });
  await page.getByRole('heading', { name: text.heading, level: 1, exact: true }).waitFor();
  const title = page.locator('.titlebar');
  await title.getByText(text.sample, { exact: true }).waitFor();
  await title.getByRole('button', { name: text.close, exact: true }).waitFor();
  await title.getByRole('button', { name: text.expand }).waitFor();
  const sidebar = page.getByRole('navigation', { name: text.sidebar });
  await sidebar.waitFor({state:'hidden'});
  await page.locator('.pref-nav').getByRole('link', { name: text.heading, exact: true }).waitFor();
  const group = page.getByRole('radiogroup', { name: text.group, exact: true });
  for (const [value, name] of [['system', text.system], ['zh-CN', '简体中文'], ['en', 'English']]) {
    await group.getByRole('radio', { name, exact: true, checked: choice === value }).waitFor();
  }
  return page.getByRole('switch', { name: text.hints, exact: true });
}

// Start with a fresh profile. Use the actual controls to leave the remaining
// packaged route checks in Chinese, independent of the machine's locale.
export async function checkLanguage(page) {
  await page.evaluate(() => { location.hash = '/settings/general'; });
  const system = await page.evaluate(() => navigator.language);
  const initial = /^en(-|$)/i.test(system) ? 'en' : 'zh-CN';
  const hints = await checkView(page, initial, 'system');
  await page.keyboard.press('Control+b');
  const sidebar = page.getByRole('navigation', { name: labels[initial].sidebar });
  await sidebar.getByRole('link', { name: labels[initial].settings, exact: true }).waitFor();
  await sidebar.getByRole('button', { name: labels[initial].collapse }).waitFor();
  await page.keyboard.press('Control+b');
  await sidebar.waitFor({state:'hidden'});
  const original = await hints.isChecked();
  const start = await page.evaluate(() => performance.timeOrigin);
  await hints.click();
  const focused = () => page.getByRole('radio', { checked: true }).evaluate(el => el === document.activeElement);
  async function reachLanguage() {
    for (let step = 0; step < 12 && !await focused(); step++) await page.keyboard.press('Shift+Tab');
    assert.ok(await focused(), 'Language must be keyboard reachable before demo preferences');
  }
  await reachLanguage();

  async function change(key, locale, choice = locale) {
    await page.keyboard.press(key);
    const current = await checkView(page, locale, choice);
    assert.ok(await focused(), 'Language change lost keyboard focus');
    assert.equal(await page.evaluate(() => localStorage.getItem('language')), choice);
    return current.isChecked();
  }
  assert.equal(await change('ArrowRight', 'zh-CN'), !original);
  assert.equal(await change('ArrowLeft', initial, 'system'), !original);
  assert.equal(await change('ArrowRight', 'zh-CN'), !original);
  assert.equal(await change('ArrowRight', 'en'), !original);
  assert.equal(await page.evaluate(() => performance.timeOrigin), start, 'Language change reloaded the page');

  await page.reload();
  const restored = await checkView(page, 'en', 'en');
  assert.equal(await restored.isChecked(), original, 'Demo preference persisted across reload');
  await restored.press('Shift+Tab');
  await reachLanguage();
  assert.equal(await change('ArrowLeft', 'zh-CN'), original);
  console.log('Verified system locale', system, 'and live language changes, focus and persistence');
}
