import assert from 'node:assert/strict';
import { chromium } from 'playwright-core';
import { createServer } from 'vite';
import { keyboard } from './keyboard.mjs';
import { checkLanguage } from './language.mjs';
import { screenshots } from './screens.mjs';

const server = await createServer({ server: { host: '127.0.0.1', port: 0, strictPort: false, hmr: false } });
try {
  await server.listen();
  const origin = new URL(server.resolvedUrls.local[0]).origin;
  const browser = await chromium.launch({ channel: 'msedge' });
  try {
    console.log('Microsoft Edge', browser.version());
    for (const locale of ['en-GB', 'zh-CN', 'fr-FR']) {
      const page = await browser.newPage({ locale, viewport: { width: 1024, height: 680 } });
      page.setDefaultTimeout(5000);
      const errors = [];
      page.on('pageerror', error => errors.push(error.message));
      await page.goto(origin + '/#/settings/general');
      assert.equal(await page.evaluate(() => navigator.language), locale);
      await checkLanguage(page);
      assert.deepEqual(errors, []);
      await page.close();
    }
    await screenshots(browser, origin);
    await keyboard(browser, origin);
  } finally {
    await browser.close();
  }
} finally {
  await server.close();
}
