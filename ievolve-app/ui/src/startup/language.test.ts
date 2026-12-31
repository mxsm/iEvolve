import { afterEach, expect, test, vi } from 'vitest';
import { setLanguage } from '../i18n/language';
import { labelSplash } from './language';

afterEach(() => {
  vi.restoreAllMocks();
  setLanguage('system');
});

test('startup labels and status follow saved and system language', () => {
  const status = document.createElement('p');
  setLanguage('en');
  const stop = labelSplash(status);
  try {
    expect(status.textContent).toBe('Loading your local workspace…');
    expect(document.title).toBe('iEvolve · Startup animation');
    expect(document.documentElement.lang).toBe('en');
    setLanguage('system');
    expect(status.textContent).toBe('正在载入本地工作区…');
    expect(document.title).toBe('iEvolve · 开机动画');
    expect(document.documentElement.lang).toBe('zh-CN');
    vi.spyOn(navigator, 'language', 'get').mockReturnValue('en-GB');
    window.dispatchEvent(new Event('languagechange'));
    expect(status.textContent).toBe('Loading your local workspace…');
  } finally { stop(); }
});
