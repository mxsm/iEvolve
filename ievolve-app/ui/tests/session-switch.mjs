import assert from 'node:assert/strict';
import { chromium } from 'playwright-core';
import { createServer } from 'vite';
import { openSampleHome, orderSession, switchPage } from './performance.mjs';

const rounds = 20;
const times = new Map([['zh-CN', []], ['en', []]]);

// Check the content immediately after the desktop timer stops. No retries or
// waits for the transcript, inspector, toolbar or initial scroll position.
async function firstSwitch(browser, origin, locale) {
  const context = await browser.newContext({ locale });
  try {
    const page = await context.newPage();
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await openSampleHome(page, origin);
    assert.equal(await page.locator('html').getAttribute('lang'), locale);
    const { elapsed } = await switchPage(page, orderSession);
    const state = await page.evaluate(() => {
      const log = document.querySelector('.chat-log');
      const visible = selector => !!document.querySelector(selector)?.getClientRects().length;
      return {
        active: document.querySelector('.side-row.sm[aria-current="page"]')?.hash,
        transcript: visible('.chat-entry .reply strong') && visible('.chat-plan'),
        composer: visible('.conversation textarea'),
        toolbar: visible('.session-tools .chat-share button') && visible('.inspector-head button'),
        inspector: visible('.inspector-all'),
        bottom: !!log && Math.abs(log.scrollHeight - log.scrollTop - log.clientHeight) < 2,
      };
    });
    assert.deepEqual(state, {
      active: '#' + orderSession[0], transcript: true, composer: true, toolbar: true, inspector: true, bottom: true,
    });
    assert.deepEqual(errors, []);
    return elapsed;
  } finally {
    await context.close();
  }
}

process.env.VITE_IEVOLVE_DATA = 'sample';
const server = await createServer({ server: { host: '127.0.0.1', port: 0, strictPort: false, hmr: false } });
try {
  await server.listen();
  const origin = new URL(server.resolvedUrls.local[0]).origin;
  const browser = await chromium.launch({ channel: 'msedge' });
  try {
    console.log('Microsoft Edge', browser.version());
    for (let i = 0; i < rounds; i++) {
      for (const [locale, samples] of times) samples.push(await firstSwitch(browser, origin, locale));
    }
  } finally {
    await browser.close();
  }
} finally {
  await server.close();
}

// Only this opt-in performance check enforces the budget. Keep every observation.
const misses = [];
for (const [locale, samples] of times) {
  const sorted = samples.toSorted((a, b) => a - b);
  const percentile = p => sorted[Math.ceil(p * samples.length) - 1];
  console.log(locale, 'first switches (ms)', samples.map(n => n.toFixed(1)).join(', '));
  console.log(locale, 'p50', percentile(.5).toFixed(1), 'ms, p95', percentile(.95).toFixed(1), 'ms');
  if (percentile(.95) >= 100) misses.push(locale);
}
assert.equal(misses.length, 0, 'First-switch p95 reached 100 ms in ' + misses.join(', '));
