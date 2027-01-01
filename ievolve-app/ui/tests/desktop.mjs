import assert from 'node:assert/strict';
import { chromium } from 'playwright-core';
import { build, createServer } from 'vite';
import { checkSamples } from './samples.mjs';
import { keyboard } from './keyboard.mjs';
import { checkLanguage } from './language.mjs';
import { uhdDisplays } from './display.mjs';
import { screenshots } from './screens.mjs';
import { checkResizing } from './resize.mjs';
import { checkWorkspace } from './workspace.mjs';

// Check the production build itself and deliberately introduce a sample import.
const options = { build: { write: false }, logLevel: 'silent' };
const initialEnv = process.env.NODE_ENV;
await build(options);
await assert.rejects(build({
  ...options,
  plugins: [{
    name: 'test-sample-import',
    transform(code, id) {
      if (id.replaceAll('\\', '/').endsWith('/src/main.tsx')) {
        return code + "\nimport('./backend/mock/sample').then(m => console.log(m.SampleBackend));";
      }
    },
  }],
}), /Sample (module|data) in production output/);
console.log('Production build excluded samples and refused an injected sample import');
if (initialEnv === undefined) delete process.env.NODE_ENV;
else process.env.NODE_ENV = initialEnv;
process.env.VITE_IEVOLVE_DATA = 'sample';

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
    const uhd = process.argv.includes('--4k');
    await screenshots(browser, origin, uhd);
    if (uhd) {
      for (const display of uhdDisplays) {
        console.log('4K keyboard check at', display.scale * 100 + '%');
        await keyboard(browser, origin, display);
      }
    } else {
      await checkWorkspace(browser, origin);
      await checkResizing(browser, origin);
      await keyboard(browser, origin);
      await checkSamples(browser, origin);
    }
  } finally {
    await browser.close();
  }
} finally {
  await server.close();
}
