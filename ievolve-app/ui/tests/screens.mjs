import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { accessibility } from './accessibility.mjs';
import { errors as errorScenes } from './scenes.mjs';

// Wait for a screen-specific element so a loader or a redirect cannot pass.
export const screens = [
  ['home', '首页', '/#/', '.home-shortcuts'],
  ['confirm', '发送前确认', '/#/?scene=confirm', '.home-summary'],
  ['develop', '开发', '/#/session/order', '.reply strong'],
  ['waiting', '等待审批', '/#/session/tokio', '.conversation .approval-card'],
  ['preview', '网页预览', '/#/session/export', '.preview-sheet'],
  ['interrupted', '执行器中断', '/#/session/pay', '.resolution.bad'],
  ['recovery', '崩溃后接手', '/#/session/flag', '.recovery-steps'],
  ['monitor', '监控总览', '/#/monitor', '.overview h1'],
  ['delivery', '交付', '/#/monitor/delivery', '.delivery h1'],
  ['compare', '几家对比', '/#/monitor/compare', '.comparison h1'],
  ['memory', '记忆', '/#/manage/memory', '.memory-page[aria-busy="false"] h1'],
  ['packs', '能力包', '/#/manage/packs', '.packs h1'],
  ['executors', '执行器', '/#/manage/executors', 'main h1:has-text("家能用")'],
  ['mcp', 'MCP 服务', '/#/manage/mcp', 'main h1:has-text("仓库带了")'],
  ['skills', '技能', '/#/manage/skills', '.skill-page h1'],
  ['access', '授权和外发', '/#/manage/access', '.access-page h1'],
  ['settings', '模型设置', '/#/settings/model', '.settings-page h1:has-text("现在用")'],
  ['setup', '首次启动', '/#/setup', '.setup h1:has-text("该拦的都拦住了")'],
  ['sandbox', '沙箱不可用', '/#/setup?scene=sandbox', '.setup h1:has-text("沙箱还用不了")'],
  ['errors', '出错卡片', '/#/dev/states?scene=errors', '.error-grid > section:nth-child(8) .error-card'],
  ['approval', '独立审批窗', '/approval.html', '.approval-body .approval-card', 640],
  ['tray', '托盘小窗', '/tray.html', '.tray-task', 400],
];

const additionalChecks = [
  ...['general', 'project', 'learning', 'appearance', 'data'].map(tab =>
    [tab, '', '/#/settings/' + tab, '.settings-page h1']),
  ...Object.entries(errorScenes).map(([scene, path]) =>
    [scene, '', '/#' + path + '?scene=' + scene, '[data-error="' + scene + '"]']),
  ['unsafe', '', '/#/session/order?scene=unsafe', '.file-head code'],
  ['large', '', '/#/session/order?scene=large', '.big-diff .diff-line'],
  ['long', '', '/#/session/order?scene=long', '.chat-log .chat-entry'],
];

const sizes = [[1440, 900], [1024, 680]];
const themes = ['dark', 'light'];
const variants = themes.flatMap(theme => sizes.map(([width, height]) => ({
  theme, width, height, key: theme + '-' + width + 'x' + height,
})));

async function openScreen(page, origin, [, , path, marker, panelWidth]) {
  // A new document also resets the in-memory examples on hash-only routes.
  await page.goto('about:blank');
  await page.goto(origin + path);
  await page.locator(marker).first().waitFor();
  if (panelWidth) {
    // Frame native-size windows on the review canvas without stretching their content.
    await page.addStyleTag({ content: `
      body { display: grid; place-content: center; background: var(--nav); }
      #root { width: ${panelWidth}px; height: 620px; background: var(--bg); }
    ` });
  }
  await page.evaluate(async () => {
    await document.fonts.ready;
    await Promise.all([...document.images].map(image => image.decode()));
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  });
}

async function capture(page, origin, screen, variant, output) {
  const [name] = screen;
  const { theme, width, height, key } = variant;
  const file = name + '-' + key + '.png';
  await openScreen(page, origin, screen);
  assert.equal(await page.locator('html').getAttribute('data-theme'), theme, file);
  const overflow = await page.evaluate(() =>
    [...document.querySelectorAll('html,body,#root,.app,.main,.titlebar,.sidebar,main,.page,.panel-window')]
      .filter(node => node.scrollWidth > node.clientWidth + 1)
      .map(node => [node.className || node.tagName, node.clientWidth, node.scrollWidth]));
  assert.deepEqual(overflow, [], 'Horizontal overflow in ' + file);
  const png = await page.screenshot({ path: join(output, file), animations: 'disabled', caret: 'hide' });
  assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [width, height], file);
  return png;
}

export async function screenshots(browser, origin) {
  const output = 'test-results/screens';
  const baseline = 'tests/reviewed';
  const compare = existsSync(baseline);
  const differences = [];
  const errors = [];
  const reports = {};
  assert.equal(new Set(screens.map(([name]) => name)).size, 22);
  await mkdir(output, { recursive: true });
  for (const variant of variants) {
    const { theme, width, height, key } = variant;
    const page = await browser.newPage({ locale: 'zh-CN', viewport: { width, height }, colorScheme: theme });
    page.setDefaultTimeout(10000);
    page.on('pageerror', error => errors.push(error.message));
    console.log('Capturing', key);
    for (const screen of screens) {
      const file = screen[0] + '-' + key + '.png';
      const png = await capture(page, origin, screen, variant, output);
      if (compare && !png.equals(await readFile(join(baseline, file)))) differences.push(file);
      reports[file] = await accessibility(page, file);
    }
    for (const extra of additionalChecks) {
      await openScreen(page, origin, extra);
      const label = 'extra-' + extra[0] + '-' + key;
      reports[label] = await accessibility(page, label);
    }
    await page.close();
  }
  await writeFile('test-results/accessibility.json', JSON.stringify(reports, null, 2));
  await writeFile(join(output, 'index.html'), gallery());
  assert.deepEqual(errors, [], 'Uncaught page errors');
  assert.deepEqual(differences, [], 'Changed screenshots. Check test-results/screens before updating reviewed files.');
  console.log('88 screenshots,', Object.keys(reports).length, 'axe scans.',
    compare ? 'Reviewed screenshots matched.' : 'First set pending maintainer review. No baseline comparison.');
}

function gallery() {
  const rows = screens.map(([name, title]) => `<section><h2>${title}</h2>${variants.map(({key, theme, width, height}) => {
    const src = name + '-' + key + '.png';
    return `<a href="${src}"><img loading="lazy" src="${src}" width="${width}" height="${height}" alt="${title}">
      ${theme === 'dark' ? '深色' : '浅色'} · ${width} × ${height}</a>`;
  }).join('')}</section>`).join('');
  return `<!doctype html><html lang="zh-CN"><meta charset="utf-8"><title>iEvolve · 截图审阅</title>
    <style>body{color:#ececec;background:#17181b;font:16px system-ui;margin:3%}
    section{display:grid;grid-template-columns:repeat(2,1fr);gap:20px;margin:40px 0}
    h2{grid-column:1/-1;margin:0}a{color:inherit;text-decoration:none}img{display:block;width:100%;height:auto;margin-bottom:6px}
    a:focus-visible,a:hover{outline:2px solid #ff8a44;outline-offset:4px}</style>
    <h1>iEvolve · 截图审阅</h1><p>22 个画面 · 88 张截图 · 点击查看原图</p>${rows}</html>`;
}
