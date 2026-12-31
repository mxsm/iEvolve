import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { checkBadge, checkOverflow, checkPixels, uhdDisplays } from './display.mjs';
import { accessibility } from './accessibility.mjs';
import { errors as errorScenes } from './scenes.mjs';

// Wait for a screen-specific element so a loader or a redirect cannot pass.
export const screens = [
  ['home', '首页', '/#/', '.home-shortcuts'],
  ['confirm', '发送前确认', '/#/?scene=confirm', '.home-summary'],
  ['history', '会话历史', '/#/history', '.history-list tbody tr'],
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
  ['general', '常用', '/#/settings/general', '.pref-language'],
  ['profile', '个人资料', '/#/settings/profile', '.identity-name input'],
  ['project', '项目设置', '/#/settings/project', '.pref-content h1'],
  ['learning', '学习和记忆', '/#/settings/learning', '.pref-content h1'],
  ['appearance', '外观和通知', '/#/settings/appearance', '.theme-gallery'],
  ['shortcuts', '键盘快捷键', '/#/settings/shortcuts', '.key-line'],
  ['data', '数据和更新', '/#/settings/data', '.pref-content h1'],
  ['settings', '模型设置', '/#/settings/model', '.settings-page h1:has-text("现在用")'],
  ['setup', '首次启动', '/#/setup', '.setup h1:has-text("设置本地工作区")'],
  ['readOnly', '只读会话', '/#/setup', '.home-shortcuts'],
  ['errors', '出错卡片', '/#/dev/states?scene=errors', '.error-grid > section:nth-child(8) .error-card'],
  ['approval', '独立审批窗', '/approval.html', '.approval-body .approval-card', 640],
  ['tray', '托盘小窗', '/tray.html', '.tray-task', 400],
];

const additionalChecks = [
  ...Object.entries(errorScenes).map(([scene, path]) =>
    [scene, '', '/#' + path + '?scene=' + scene, '[data-error="' + scene + '"]']),
  ['unsafe', '', '/#/session/order?scene=unsafe', '.file-head code'],
  ['large', '', '/#/session/order?scene=large', '.big-diff .diff-line'],
  ['long', '', '/#/session/order?scene=long', '.chat-log .chat-entry'],
];

const englishTitles = {
  home: 'Home', history: 'Session history', confirm: 'Review before sending', develop: 'Development', waiting: 'Awaiting approval',
  preview: 'Web preview', interrupted: 'Agent disconnected', recovery: 'Crash recovery',
  monitor: 'Overview', delivery: 'Delivery', compare: 'Compare results', memory: 'Memory',
  packs: 'Capability packs', executors: 'Executors', mcp: 'MCP services', skills: 'Skills',
  access: 'Permissions and sharing', settings: 'Model settings', setup: 'First run', readOnly: 'Read-only chat',
  general: 'General', profile: 'Profile', project: 'Project settings', learning: 'Learning & memory',
  appearance: 'Appearance & notifications', shortcuts: 'Keyboard shortcuts', data: 'Data & updates',
  errors: 'Error cards', approval: 'Approval window', tray: 'Tray panel',
};
const englishMarkers = {
  executors: 'main h1:has-text("ready,")',
  mcp: 'main h1:has-text("One repository service needs approval")',
  settings: '.settings-page h1:has-text("Using")',
  setup: '.setup h1:has-text("Set up your workspace")',
};

const regular = [[1024, 680], [1440, 900], [2560, 1392]].map(([width, height]) => ({ width, height, scale: 1 }));
const themes = ['dark', 'light'];
const languages = ['zh-CN', 'en'];

async function checkEnglish(page, label) {
  const untranslated = await page.evaluate(() => {
    const issues = [];
    const han = /\p{Script=Han}/u;
    function check(element, field, value) {
      if (!value || !han.test(value)) return;
      issues.push([element.tagName, element.className?.baseVal ?? element.className, field, value.slice(0, 160)]);
    }
    check(document.documentElement, 'title', document.title);
    for (const element of document.body.querySelectorAll('*')) {
      for (const name of ['aria-label', 'aria-description', 'aria-valuetext', 'title', 'placeholder', 'alt']) {
        if (element.hasAttribute(name)) check(element, name, element.getAttribute(name));
      }
    }
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) {
      const element = walker.currentNode.parentElement;
      let text = walker.currentNode.textContent.trim();
      if (!han.test(text) || element.closest('script,style,[hidden]')) continue;
      // User code and raw output are intentionally literal. Always check their UI attributes.
      if (element.closest('.diff-line .t, .terminal-output, .panel-record .mono')) continue;
      if (text === '简体中文' && element.closest('.language-options label[lang="zh-CN"]')) continue;
      if (location.hash.includes('scene=unsafe')) text = text.replaceAll('测试按钮', '');
      check(element, 'text', text);
    }
    return issues;
  });
  assert.deepEqual(untranslated, [], 'Untranslated English UI in ' + label);
}

async function openScreen(page, origin, [name, , path, marker, panelWidth], variant, label) {
  const { theme, language, width, height } = variant;
  if (page.viewportSize().width !== width || page.viewportSize().height !== height) {
    await page.setViewportSize({ width, height });
  }
  // A new document also resets the in-memory examples on hash-only routes.
  await page.goto('about:blank');
  await page.goto(origin + path);
  if (name === 'readOnly') {
    await page.getByRole('button', { name: language === 'en' ? 'Use read-only mode' : '本地只读会话' }).click();
  }
  const selector = language === 'en' ? englishMarkers[name] ?? marker : marker;
  await page.locator(selector).first().waitFor();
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
  assert.equal(await page.locator('html').getAttribute('data-theme'), theme, label);
  assert.equal(await page.locator('html').getAttribute('lang'), language, label);
  if (language === 'en') await checkEnglish(page, label);
}

async function capture(page, origin, screen, variant, output, file) {
  const { width, height } = variant;
  const panelWidth = screen[4];
  await openScreen(page, origin, screen, variant, file);
  await checkOverflow(page, file);
  if (screen[0] === 'home') {
    const input = await page.locator('.home-box').boundingBox();
    const suggestions = await page.locator('.home-suggestions').boundingBox();
    assert.ok(input && suggestions && input.y > height * .21 && input.y + input.height < suggestions.y &&
      suggestions.y < height && input.width <= 889, 'Keep the composer above the quick actions in ' + file);
    const emblem = page.locator('.home-emblem');
    const logo = page.locator('.home-emblem img');
    const motion = () => emblem.evaluate(node => node.getAnimations({ subtree: true }).map(a => a.animationName));
    const names = await motion();
    await page.locator('.home-nucleus img[src*="core-orbit"]').waitFor();
    assert(await logo.evaluate(el => el.decode().then(() => el.naturalWidth >= 192)), 'Orbit must decode in ' + file);
    assert(names.includes('wave-light') && names.includes('wave-particle'),
      'Expected motion on the atom and waves in ' + file);
    // The highlight reaches its rightmost position at the end of the first sweep.
    await emblem.evaluate(node => {
      const light = node.getAnimations({ subtree: true }).find(a => a.animationName === 'wave-light');
      light.pause();
      light.currentTime = light.effect.getTiming().duration;
    });
    await checkOverflow(page, file + ' at the end of the wave sweep');
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.locator('.home-nucleus img:not([src*="core-orbit"])').waitFor();
    assert.deepEqual(await motion(), [], 'Reduced motion must stop all decorative animation in ' + file);
    assert(await logo.isVisible() && await emblem.evaluate(node => getComputedStyle(node).backgroundImage.includes('orbit-')),
      'Reduced motion must keep the full illustration in ' + file);
    await page.emulateMedia({ reducedMotion: null });
  }
  if (screen[0] === 'monitor') {
    await checkBadge(page, file);
    const heading = await page.locator('.section-heading h1').innerText();
    assert.equal(await page.getByRole('region', { name: heading, exact: true }).locator('time').count(), 1, file);
    const sidebar = await page.locator('.sidebar').boundingBox();
    assert.ok(sidebar && sidebar.x === 0 && sidebar.y === 0 && sidebar.height === height,
      'Sidebar must touch the left, top and bottom window edges in ' + file);
  }
  if (screen[0] === 'memory' && variant.language === 'en') {
    const chart = await page.locator('.memory-plot svg').boundingBox();
    const line = await page.locator('.memory-waterline rect').last().boundingBox();
    assert.ok(chart && line && chart.height > 0, 'Missing English memory plot in ' + file);
    assert.ok(Math.abs(line.y - chart.y - chart.height * 0.365) < 1, 'Misplaced memory waterline in ' + file);
    assert.equal(line.width, chart.width, file);
  }
  if (panelWidth) {
    assert.deepEqual(await page.locator('.panel-window').boundingBox(), {
      x: (width - panelWidth) / 2, y: (height - 620) / 2, width: panelWidth, height: 620,
    }, file);
  }
  const png = await page.screenshot({ path: join(output, file), animations: 'disabled', caret: 'hide' });
  checkPixels(png, variant, file);
  if (panelWidth) {
    // The screenshot uses a review canvas. Run axe with the actual panel viewport.
    await page.setViewportSize({ width: panelWidth, height: 620 });
    assert.deepEqual(await page.locator('.panel-window').boundingBox(), {
      x: 0, y: 0, width: panelWidth, height: 620,
    }, file);
    await checkOverflow(page, file);
    if (variant.language === 'en') await checkEnglish(page, file);
  }
  return png;
}

export async function screenshots(browser, origin, uhd = false) {
  const displays = uhd ? uhdDisplays : regular;
  const variants = displays.flatMap(display => themes.flatMap(theme => languages.map(language => ({
    ...display, theme, language,
    key: (language === 'en' ? 'en-' : '') + theme + '-' + display.width + 'x' + display.height,
  }))));
  const output = uhd ? 'test-results/4k' : 'test-results/screens';
  const baseline = uhd ? 'tests/reviewed-4k' : 'tests/reviewed';
  const compare = existsSync(baseline);
  const differences = [];
  const errors = [];
  const reports = {};
  assert.equal(new Set(screens.map(([name]) => name)).size, 30);
  assert.equal(variants.length, uhd ? 8 : 12);
  assert.equal(additionalChecks.length, 11);
  await mkdir(output, { recursive: true });
  async function run(variant) {
    const { theme, language, width, height, key } = variant;
    // A separate context per variant isolates storage, permissions and BroadcastChannel traffic.
    const page = await browser.newPage({
      locale: language === 'en' ? 'en-GB' : 'zh-CN', viewport: { width, height }, deviceScaleFactor: variant.scale, colorScheme: theme,
    });
    page.setDefaultTimeout(10000);
    page.on('pageerror', error => errors.push([key, page.url(), error.message]));
    console.log('Capturing', key);
    try {
      for (const screen of screens) {
        const file = screen[0] + '-' + key + '.png';
        const png = await capture(page, origin, screen, variant, output, file);
        if (compare && !png.equals(await readFile(join(baseline, file)))) differences.push(file);
        reports[file] = await accessibility(page, file);
      }
      for (const extra of additionalChecks) {
        const label = 'extra-' + extra[0] + '-' + key;
        await openScreen(page, origin, extra, variant, label);
        reports[label] = await accessibility(page, label);
      }
    } finally { await page.close(); }
  }
  const queue = variants.values();
  async function worker() {
    for (const variant of queue) await run(variant);
  }
  const workers = await Promise.allSettled(Array.from({ length: uhd ? 2 : 4 }, worker));
  const failures = workers.filter(result => result.status === 'rejected').map(result => result.reason);
  if (failures.length) throw new AggregateError(failures, 'Desktop review failed');
  const labels = Object.keys(reports).sort();
  const count = screens.length * variants.length;
  assert.equal(labels.filter(label => label.endsWith('.png')).length, count);
  assert.equal(labels.length, count + additionalChecks.length * variants.length);
  const ordered = Object.fromEntries(labels.map(label => [label, reports[label]]));
  await writeFile(uhd ? join(output, 'accessibility.json') : 'test-results/accessibility.json', JSON.stringify(ordered, null, 2));
  await writeFile(join(output, 'index.html'), gallery(displays, variants, count, uhd));
  assert.deepEqual(errors, [], 'Uncaught page errors');
  assert.deepEqual(differences, [], `Changed screenshots. Check ${output} before updating reviewed files.`);
  console.log(count, 'screenshots,', labels.length, 'axe scans.',
    compare ? 'Reviewed screenshots matched.' : 'First set pending maintainer review. No baseline comparison.');
}

function gallery(displays, variants, count, uhd) {
  const sizeLabel = ({ width, height, scale }) => uhd ? `3840 × 2160 · ${scale * 100}%` : `${width} × ${height}`;
  const titles = screens.map(([id, zh]) => `<option value="${id}">${zh} · ${englishTitles[id]}</option>`).join('');
  const dimensions = displays.map(display => `<option value="${display.width}">${sizeLabel(display)}</option>`).join('');
  const rows = screens.map(([name, title]) => {
    const images = variants.map(variant => {
      const { key, theme, language, width, height } = variant;
      const src = name + '-' + key + '.png';
      const dark = theme === 'dark';
      const label = language === 'en' ? 'English · ' + (dark ? 'Dark' : 'Light') : '简体中文 · ' + (dark ? '深色' : '浅色');
      return `<a href="${src}" data-screen="${name}" data-language="${language}" data-theme="${theme}" data-width="${width}"
        lang="${language}" target="_blank" rel="noopener">
        <img loading="lazy" src="${src}" width="${width}" height="${height}" alt="${language === 'en' ? englishTitles[name] : title}">
        <span>${label}</span> <span>${sizeLabel(variant)} ↗</span>
      </a>`;
    }).join('');
    return `<section><h2>${title} <span lang="en">${englishTitles[name]}</span></h2>${images}</section>`;
  }).join('');
  return `<!doctype html><html lang="zh-CN"><head><meta charset="utf-8">
    <meta name="viewport" content="width=device-width, initial-scale=1">
    <title>iEvolve · 截图审阅 · Screenshot review</title>
    <style>
      :root{color-scheme:dark;scroll-padding-top:140px}
      body{color:#ececef;background:#17181b;font:15px/1.5 system-ui;margin:0 auto;padding:2% 4%;max-width:2100px}
      h1{font-size:clamp(20px,3vw,32px);margin-bottom:4px}
      h2{grid-column:1/-1;font-size:21px;margin:0}
      h2 span,p,label,a span+span{color:#bfc3cc}
      h2 span{font-weight:400;margin-left:6px}
      form{display:flex;flex-wrap:wrap;align-items:end;gap:12px;padding-block:14px;border-block:1px solid #42454b;
        background:#17181b;position:sticky;top:0}
      label{display:grid;gap:4px;font-size:13px;min-width:0}
      button,select{font:inherit;font-size:14px;border-radius:7px;border:1px solid #686b74;color:#f6f6f8;background:#27292e;padding:8px;min-width:0}
      select,button{cursor:pointer;min-height:40px}
      output{margin-left:auto;align-self:center;color:#ffad73;font-variant-numeric:tabular-nums}
      section{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:20px;margin:36px 0 52px}
      a{color:inherit;text-decoration:none;display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:8px}
      img{display:block;width:100%;height:auto;background:#26282c}
      :focus-visible,a:hover{outline:2px solid #ff8a44;outline-offset:4px}
      [hidden]{display:none}
      @media(max-width:980px){form{position:static}label{flex:1 1 40%}}
      @media(max-width:720px){section{grid-template-columns:minmax(0,1fr)}label:first-child{flex-basis:100%}}
    </style></head><body>
    <header><h1>iEvolve · 截图审阅 <span lang="en">/ Screenshot review</span></h1>
      <p>30 个画面，${count} 张候选截图。点击图片在新标签页查看原图。<br>
      <span lang="en">30 screens, ${count} candidates. Open an image in a new tab to review it at full size.</span></p></header>
    <form>
      <label>画面 · Screen<select name="screen"><option value="">全部画面 · All screens</option>${titles}</select></label>
      <label>语言 · Language<select name="language"><option value="">全部 · Both</option>
        <option value="zh-CN">简体中文</option><option value="en" lang="en">English</option></select></label>
      <label>主题 · Theme<select name="theme"><option value="">全部 · Both</option>
        <option value="dark">深色 · Dark</option><option value="light">浅色 · Light</option></select></label>
      <label>尺寸 · Size<select name="width"><option value="">全部 · All</option>${dimensions}</select></label>
      <button type="reset">重置 · Reset</button><output aria-label="显示数量 · Images shown">${count} / ${count}</output>
    </form>
    <main>${rows}</main>
    <script>
      const form = document.querySelector('form');
      const images = document.querySelectorAll('main a');
      function filter() {
        const selected = [...new FormData(form)].filter(([,value]) => value);
        let visible = 0;
        for (const image of images) {
          image.hidden = selected.some(([key,value]) => image.dataset[key] !== value);
          if (!image.hidden) visible++;
        }
        for (const row of document.querySelectorAll('section')) row.hidden = !row.querySelector('a:not([hidden])');
        document.querySelector('output').textContent = visible + ' / ' + images.length;
      }
      form.addEventListener('change', filter);
      form.addEventListener('reset', () => setTimeout(filter, 0));
      filter();
    </script></body></html>`;
}
