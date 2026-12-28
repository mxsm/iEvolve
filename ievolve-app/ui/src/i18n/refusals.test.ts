import { afterEach, expect, test } from 'vitest';
import { refusalText, setLanguage, tr } from '.';

afterEach(() => setLanguage('system'));

test('event offsets and undo message numbers stay exact in both languages', () => {
  const number = '18446744073709551615';
  const events = { code: 'invalid_cursor', details: { action: 'events', after: number } };
  const undo = { code: 'workspace_changed', details: { action: 'undo', message: number } };
  setLanguage('en');
  expect(refusalText(tr, events)).toContain('after event ' + number);
  expect(refusalText(tr, undo)).toContain('Undo message ' + number);
  setLanguage('zh-CN');
  expect(refusalText(tr, events)).toContain('事件 ' + number + ' 之后');
  expect(refusalText(tr, undo)).toContain('第 ' + number + ' 条消息');
});

test('unknown codes cannot look up translations or reveal arbitrary details', () => {
  for (const code of ['__proto__', 'constructor', 'home.send', '$t(home.send)', '{{provider}}']) {
    const reason = { code, details: { action: 'run', provider: 'private', defaultValue: 'private' } };
    setLanguage('en');
    expect(refusalText(tr, reason)).toBe(`Could not complete this action (${code}).`);
    setLanguage('zh-CN');
    expect(refusalText(tr, reason)).toBe(`无法完成此操作（${code}）。`);
  }
});

test('provider names are literal values and cannot override the language or key', () => {
  const details = { provider: '$t(home.send) <b>local</b>', lng: 'en', action: 'toString', defaultValue: 'private' };
  setLanguage('zh-CN');
  expect(refusalText(tr, { code: 'provider_unavailable', details })).toBe(`暂时无法连接 ${details.provider}，请稍后重试。`);
  setLanguage('en');
  expect(refusalText(tr, { code: 'credential_unavailable', details })).toBe(`Could not access the credentials for ${details.provider}.`);
});
