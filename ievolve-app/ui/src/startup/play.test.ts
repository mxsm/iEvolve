import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { play } from './play';

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); });

async function begin(reduced = false) {
  const video = document.createElement('video');
  const still = new Image();
  still.hidden = true;
  video.play = vi.fn().mockResolvedValue(undefined);
  video.pause = vi.fn();
  const shown = vi.fn().mockResolvedValue(undefined);
  const finished = vi.fn();
  void play(video, still, reduced, shown).then(finished);
  await vi.advanceTimersByTimeAsync(0);
  expect(shown).toHaveBeenCalledOnce();
  return { video, still, finished };
}

test.each(['click', 'keydown'])('%s skips immediately and late errors do nothing', async event => {
  const { video, finished } = await begin();
  window.dispatchEvent(new Event(event));
  video.dispatchEvent(new Event('error'));
  await vi.advanceTimersByTimeAsync(1500);
  expect(finished).toHaveBeenCalledOnce();
});

test('normal playback waits for ended', async () => {
  const { video, finished } = await begin();
  video.dispatchEvent(new Event('playing'));
  await vi.advanceTimersByTimeAsync(3000);
  expect(finished).not.toHaveBeenCalled();
  video.dispatchEvent(new Event('ended'));
  await vi.advanceTimersByTimeAsync(0);
  expect(finished).toHaveBeenCalledOnce();
});

test.each(['reduced', 'error', 'stalled'])('%s displays the final frame for half a second', async reason => {
  const { video, still, finished } = await begin(reason === 'reduced');
  if (reason === 'reduced') expect(video.play).not.toHaveBeenCalled();
  if (reason === 'error') video.dispatchEvent(new Event('error'));
  if (reason === 'stalled') await vi.advanceTimersByTimeAsync(1000);
  expect(still.hidden).toBe(false);
  expect(video.hidden).toBe(true);
  await vi.advanceTimersByTimeAsync(499);
  expect(finished).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(finished).toHaveBeenCalledOnce();
});
