import assert from 'node:assert/strict';

// The same physical pixels at native, 150% and double Windows display scale.
export const uhdDisplays = [1, 1.5, 2].map(scale => ({ width: 3840 / scale, height: 2160 / scale, scale }));

export function checkPixels(png, { width, height, scale }, label) {
  assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [width * scale, height * scale], label);
}

export async function checkOverflow(page, file) {
  const overflow = await page.evaluate(() =>
    [...document.querySelectorAll('html,body,#root,.app,.main,.titlebar,.sidebar,main,.page,.panel-window')]
      .filter(node => node.scrollWidth > node.clientWidth + 1)
      .map(node => [node.className || node.tagName, node.clientWidth, node.scrollWidth]));
  assert.deepEqual(overflow, [], 'Horizontal overflow in ' + file);
}

export async function checkStillPreview(page) {
  const preview = page.locator('.motion-demo');
  await preview.locator('.motion-calm').waitFor();
  const toggle = preview.locator('button[aria-expanded=true]');
  assert.ok(await toggle.evaluate(el => el === document.activeElement), 'Keep the close button focused');
  assert.ok(await preview.evaluate(node => {
    const box = node.getBoundingClientRect();
    const main = node.closest('main').getBoundingClientRect();
    return box.top >= main.top - 1 && box.bottom <= main.bottom + 1 && !node.getAnimations({ subtree: true }).length;
  }), 'The still preview and its toggle must both stay visible');
  assert.equal(await preview.locator('img[src*="core-orbit"]').count(), 0);
  await page.keyboard.press('Enter');
  await preview.locator('.home-emblem').waitFor({ state: 'detached' });
}

// Axe can leave a single digit unscored. Both badge colors are opaque sRGB.
export async function checkBadge(page, label) {
  const colors = await page.locator('.side-row[aria-current] .badge').evaluate(node => {
    const { color, backgroundColor } = getComputedStyle(node);
    return [color, backgroundColor];
  });
  const [dark, light] = colors.map(color => {
    assert.match(color, /^rgb\(\d+, \d+, \d+\)$/, label);
    const [r, g, b] = color.match(/\d+/g).map(channel => {
      const value = Number(channel) / 255;
      return value <= .04045 ? value / 12.92 : ((value + .055) / 1.055) ** 2.4;
    });
    return .2126 * r + .7152 * g + .0722 * b;
  }).sort((a, b) => a - b);
  const ratio = (light + .05) / (dark + .05);
  assert.ok(ratio >= 4.5, `${label} pending count contrast ${ratio.toFixed(2)}:1`);
}
