import loop from '../pages/home/core-orbit.webp';

/** Bound playback even on slow decoders. A click or key always skips the splash. */
export function play(image: HTMLImageElement, reduced: boolean, show: () => Promise<void>) {
  return new Promise<void>(resolve => {
    const controller = new AbortController();
    const { signal } = controller;
    const still = image.src;
    const media = matchMedia('(prefers-reduced-motion: reduce)');
    let timer: ReturnType<typeof setTimeout>;
    function finish() {
      if (signal.aborted) return;
      controller.abort();
      clearTimeout(timer);
      resolve();
    }
    function pause() {
      if (signal.aborted) return;
      document.documentElement.dataset.calm = 'true';
      if (image.src !== still) image.src = still;
      clearTimeout(timer);
      timer = setTimeout(finish, 500);
    }
    window.addEventListener('keydown', finish, { signal });
    window.addEventListener('click', finish, { signal });
    media.addEventListener('change', pause, { signal });
    if (reduced || media.matches) pause();
    else {
      document.documentElement.dataset.calm = 'false';
      image.addEventListener('error', pause, { once: true, signal });
      image.src = loop;
      timer = setTimeout(finish, 1800);
    }
    void show().catch(finish);
  });
}
