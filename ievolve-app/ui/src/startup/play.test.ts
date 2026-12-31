import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { play } from './play';

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

async function begin(reduced = false, os = false) {
  const media = Object.assign(new EventTarget(), { matches: os });
  vi.stubGlobal('matchMedia', () => media);
  const image = new Image();
  image.src = '/atom.webp';
  const shown = vi.fn().mockResolvedValue(undefined);
  const finished = vi.fn();
  void play(image, reduced, shown).then(finished);
  await vi.advanceTimersByTimeAsync(0);
  expect(shown).toHaveBeenCalledOnce();
  return { image, media, finished };
}

test.each(['click', 'keydown'])('%s skips immediately and late errors do nothing', async event => {
  const { image, finished } = await begin();
  window.dispatchEvent(new Event(event));
  image.dispatchEvent(new Event('error'));
  await vi.advanceTimersByTimeAsync(0);
  expect(finished).toHaveBeenCalledOnce();
  expect(vi.getTimerCount()).toBe(0);
});

test('normal playback is bounded even before the first frame loads', async () => {
  const { image, finished } = await begin();
  expect(image.src).toContain('core-orbit');
  await vi.advanceTimersByTimeAsync(1799);
  expect(finished).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(finished).toHaveBeenCalledOnce();
});

test.each(['reduced', 'OS setting', 'error', 'OS change'])('%s shows the still for half a second', async reason => {
  const { image, media, finished } = await begin(reason === 'reduced', reason === 'OS setting');
  if (reason === 'error') image.dispatchEvent(new Event('error'));
  if (reason === 'OS change') {
    media.matches = true;
    media.dispatchEvent(new Event('change'));
  }
  expect(image.src).toMatch(/\/atom.webp$/);
  expect(document.documentElement.dataset.calm).toBe('true');
  await vi.advanceTimersByTimeAsync(499);
  expect(finished).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(finished).toHaveBeenCalledOnce();
});
