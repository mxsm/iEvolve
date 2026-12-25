/** Play once, with a bounded fallback if decoding fails or the video never starts. */
export function play(video: HTMLVideoElement, still: HTMLImageElement, reduced: boolean, show: () => Promise<void>) {
  return new Promise<void>(resolve => {
    const controller = new AbortController();
    const { signal } = controller;
    let timer: ReturnType<typeof setTimeout>;
    function finish() {
      if (signal.aborted) return;
      controller.abort();
      clearTimeout(timer);
      video.pause();
      resolve();
    }
    function fallback() {
      if (signal.aborted || video.hidden) return;
      clearTimeout(timer);
      video.hidden = true;
      still.hidden = false;
      video.pause();
      timer = setTimeout(finish, 500);
    }
    window.addEventListener('keydown', finish, { signal });
    window.addEventListener('click', finish, { signal });
    video.addEventListener('ended', finish, { signal });
    video.addEventListener('error', fallback, { signal });
    video.addEventListener('playing', () => {
      if (!video.hidden) clearTimeout(timer);
    }, { once: true, signal });
    if (reduced) fallback();
    void show().then(() => {
      if (signal.aborted || reduced) return;
      timer = setTimeout(fallback, 1000);
      video.muted = true;
      video.src = '/startup/startup.webm';
      void video.play().catch(fallback);
    }, finish);
  });
}
