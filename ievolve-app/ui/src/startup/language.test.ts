import { afterEach, expect, test, vi } from 'vitest';
import { setLanguage } from '../i18n/language';
import { labelSplash } from './language';

afterEach(() => {
  vi.restoreAllMocks();
  setLanguage('system');
});

test('startup labels and reduced-motion image follow saved and system language', () => {
  const video = document.createElement('video');
  const still = new Image();
  setLanguage('en');
  const stop = labelSplash(video, still);
  try {
    expect(video.getAttribute('aria-label')).toBe('Startup animation');
    expect(still.alt).toBe('iEvolve · Startup animation');
    expect(document.documentElement.lang).toBe('en');
    setLanguage('system');
    expect(video.getAttribute('aria-label')).toBe('开机动画');
    expect(still.alt).toBe('iEvolve · 开机动画');
    expect(document.documentElement.lang).toBe('zh-CN');
    vi.spyOn(navigator, 'language', 'get').mockReturnValue('en-GB');
    window.dispatchEvent(new Event('languagechange'));
    expect(video.getAttribute('aria-label')).toBe('Startup animation');
  } finally { stop(); }
});
