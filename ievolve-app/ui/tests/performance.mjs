import assert from 'node:assert/strict';
import { setTimeout as delay } from 'node:timers/promises';

export const orderSession = ['/session/order', '.inspector-all'];
const transitions = [
  orderSession,
  ['/session/tokio', '.approval-card'],
  ['/session/export', '.preview-sheet'],
  ['/session/pay', '.resolution.bad'],
  ['/session/flag', '.recovery-steps'],
  ['/monitor', '.overview h1'],
  ['/monitor/delivery', '.delivery h1'],
  ['/monitor/compare', '.comparison h1'],
  ['/manage/memory', '.memory-page h1'],
  ['/manage/packs', '.packs h1'],
  ['/manage/executors', '.tools-page h1'],
  ['/manage/skills', '.skill-page h1'],
  ['/manage/mcp', '.tools-page h1'],
  ['/manage/access', '.access-page h1'],
  ['/settings/model', '.settings-page h1'],
  ['/setup', '.setup h1'],
  ['/', '.home-shortcuts'],
];

export async function openSampleHome(page, origin) {
  await page.goto(origin + '/');
  await page.locator('.home-shortcuts').waitFor();
  await page.evaluate(() => document.fonts.ready);
}

// Measure inside the webview so a slow automation round trip cannot inflate a switch.
export async function switchPage(page, [hash, marker]) {
  return page.evaluate(async ({ hash, marker }) => {
    const gaps = [];
    const start = performance.now();
    let previous = start;
    location.hash = hash;
    do {
      await new Promise(resolve => requestAnimationFrame(resolve));
      const now = performance.now();
      gaps.push(Math.round(now - previous));
      previous = now;
      if (document.querySelector(marker)?.getClientRects().length) return { elapsed: performance.now() - start, gaps };
    } while (performance.now() - start < 3000);
    throw new Error('No visible content for ' + hash);
  }, { hash, marker });
}

async function scroll(page, scene, selector, count) {
  await switchPage(page, ['/session/order?scene=' + scene, selector]);
  const sample = await page.locator(selector).evaluate(async node => {
    const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
    await document.fonts.ready;
    await frame();
    await frame();
    const intervals = [];
    const tasks = [];
    const observer = new PerformanceObserver(list => tasks.push(...list.getEntries().map(e => e.duration)));
    observer.observe({ type: 'longtask' });
    const extent = node.scrollHeight - node.clientHeight;
    let last = await frame();
    for (let i = 0; i <= 160; i++) {
      // Virtual rows replace estimates as they enter the viewport. Drag
      // across the current track, including any extra height from wrapping.
      node.scrollTop = (node.scrollHeight - node.clientHeight) * i / 160;
      const now = await frame();
      intervals.push(now - last);
      last = now;
    }
    await frame();
    await frame();
    observer.disconnect();
    // The verification card follows the transcript. Check the last virtual row
    // itself, even if its translated footer exceeds the old text sample.
    const lastRow = Array.from(node.querySelectorAll('.diff-line,.chat-entry')).at(-1);
    return {
      extent, max: Math.max(...intervals), p95: intervals.toSorted((a, b) => a - b)[152], tasks,
      remaining: Math.abs(node.scrollHeight - node.clientHeight - node.scrollTop),
      tail: lastRow?.innerText ?? '', rows: node.querySelectorAll('.diff-line,.chat-entry').length,
    };
  });
  assert.ok(sample.extent > 0 && sample.remaining < 2 && sample.tail.includes(String(count)), scene + ' did not reach the end, remaining pixels ' + sample.remaining);
  assert.ok(sample.rows > 0 && sample.rows < 100, 'Expected a virtualized list');
  console.log(scene, count, 'rows, p95', sample.p95.toFixed(1), 'ms, long tasks', sample.tasks);
  report(scene + ' worst frame', sample.max, 50);
}

// Hardware-dependent budgets are reported separately from functional assertions.
function report(name, duration, budget) {
  console.log(name, duration.toFixed(1), 'ms /', budget, 'ms', duration <= budget ? 'within target' : 'OVER TARGET');
}

export async function measure(page, readyMs) {
  console.log('Performance observations in', await page.locator('html').getAttribute('lang'));
  report('Process start to home with fonts (including debugger attachment)', readyMs, 1500);
  // Retain every first observation. A second pass with a short pause between
  // switches helps distinguish isolated frame stalls from consistently slow views.
  for (const pause of [0, 80]) {
    console.log(pause ? 'Repeat with 80 ms between switches' : 'First pass, consecutive switches');
    for (const route of transitions) {
      if (pause) await delay(pause);
      const { elapsed, gaps } = await switchPage(page, route);
      report(route[0], elapsed, 100);
      if (elapsed > 100) console.log('Frame intervals before visible content (ms)', gaps);
    }
  }
  await scroll(page, 'large', '.big-diff', 5000);
  await switchPage(page, ['/', '.home-shortcuts']);
  await scroll(page, 'long', '.chat-log', 1000);
  const log = page.locator('.chat-log');
  const panel = page.locator('[data-panel-toggle]:visible, .inspector-head button:last-child:visible');
  const anchor = () => log.evaluate(async node => {
    for (let i = 0; i < 6; i++) await new Promise(resolve => requestAnimationFrame(resolve));
    const top = node.getBoundingClientRect().top;
    const first = Array.from(node.querySelectorAll('.chat-entry')).find(row => row.getBoundingClientRect().bottom > top);
    return Number(first?.dataset.index);
  });
  await log.evaluate(node => { node.scrollTop = node.scrollHeight / 2; });
  const current = await anchor();
  for (let i = 0; i < 2; i++) {
    await panel.click();
    assert.ok(Math.abs(await anchor() - current) < 3, 'Panel toggle lost the message being read');
  }
  await switchPage(page, ['/', '.home-shortcuts']);
}
