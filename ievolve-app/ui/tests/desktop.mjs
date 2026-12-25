import { chromium } from 'playwright-core';
import { createServer } from 'vite';
import { keyboard } from './keyboard.mjs';
import { screenshots } from './screens.mjs';

const server = await createServer({ server: { host: '127.0.0.1', port: 0, strictPort: false, hmr: false } });
try {
  await server.listen();
  const origin = new URL(server.resolvedUrls.local[0]).origin;
  const browser = await chromium.launch({ channel: 'msedge' });
  try {
    console.log('Microsoft Edge', browser.version());
    await screenshots(browser, origin);
    await keyboard(browser, origin);
  } finally {
    await browser.close();
  }
} finally {
  await server.close();
}
