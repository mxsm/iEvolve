import { afterEach, expect, test, vi } from 'vitest';
import { formatDate, formatNumber, formatTime, getLocale, resolveLanguage, setLanguage, tr } from '.';
import { resources } from './resources';

afterEach(() => {
  vi.restoreAllMocks();
  setLanguage('system');
});

test('use the system locale or an explicit override with a Chinese fallback', () => {
  expect(resolveLanguage('system', 'en-GB')).toBe('en');
  expect(resolveLanguage('system', 'EN')).toBe('en');
  expect(resolveLanguage('system', 'zh-Hans-CN')).toBe('zh-CN');
  expect(resolveLanguage('system', 'fr-FR')).toBe('zh-CN');
  expect(resolveLanguage('zh-CN', 'en-AU')).toBe('zh-CN');
  expect(resolveLanguage('en', 'zh-CN')).toBe('en');
});

test('follow live locale changes only in system mode and observe other windows', () => {
  const lang = vi.spyOn(navigator, 'language', 'get').mockReturnValue('en-GB');
  setLanguage('system');
  expect(getLocale()).toBe('en');
  lang.mockReturnValue('ja-JP');
  window.dispatchEvent(new Event('languagechange'));
  expect(document.documentElement.lang).toBe('zh-CN');
  setLanguage('en');
  window.dispatchEvent(new Event('languagechange'));
  expect(document.documentElement.lang).toBe('en');
  expect(localStorage.getItem('language')).toBe('en');
  localStorage.setItem('language', 'invalid');
  window.dispatchEvent(new StorageEvent('storage', { key: 'language' }));
  expect(getLocale()).toBe('zh-CN');
});

test('use active language for plurals, numbers and timestamps', () => {
  setLanguage('en');
  expect(tr('nav.sessions', { count: 1 })).toBe('1 session');
  expect(tr('nav.sessions', { count: 2000 })).toBe('All 2,000 sessions');
  expect(formatNumber(12345.6)).toBe('12,345.6');
  expect(formatNumber(12345.6, { useGrouping: false })).toBe('12345.6');
  expect(formatNumber(12345.6)).toBe('12,345.6');
  const when = new Date(2026, 6, 8, 15, 16);
  expect(formatDate(when)).toBe('Jul 8');
  expect(formatTime(when)).toBe('15:16');
  setLanguage('zh-CN');
  expect(formatNumber(12345.6)).toBe('12,345.6');
  expect(formatDate(when)).toBe('7月8日');
  expect(tr('nav.sessions', { count: 1 })).toContain('会话');
});

function catalog(data: object, prefix = ''): Record<string, string> {
  const entries: Record<string, string> = {};
  for (const [name, value] of Object.entries(data)) {
    const key = prefix + name;
    if (typeof value === 'string') entries[key] = value;
    else Object.assign(entries, catalog(value, key + '.'));
  }
  return entries;
}

test('all bundled translations have matching keys, variables and plural forms', () => {
  const zh = catalog(resources['zh-CN'].translation);
  const en = catalog(resources.en.translation);
  const inputs = (text: string) => [...text.matchAll(/{{\s*([\w.]+)/g)].map(match => match[1]).sort();
  for (const [key, value] of Object.entries(en)) {
    const counterpart = zh[key.replace(/_one$/, '_other')];
    expect(value.trim(), key).toBeTruthy();
    expect(counterpart?.trim(), key).toBeTruthy();
    expect(inputs(value), key).toEqual(inputs(counterpart!));
  }
  for (const key of Object.keys(zh)) {
    expect(en[key], key).toBeTruthy();
    if (key.endsWith('_other')) expect(en[key.replace(/_other$/, '_one')], key).toBeTruthy();
  }
});
