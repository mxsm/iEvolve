import { afterEach, expect, test, vi } from 'vitest';
import { setLanguage } from '../i18n/language';
import { SampleBackend } from './mock/sample';

afterEach(() => {
  setLanguage('zh-CN');
  vi.useRealTimers();
});

test('task snapshots, drafts and streaming replies keep their identities when the language changes', async () => {
  vi.useFakeTimers();
  const backend = new SampleBackend();
  const project = 'shop-core';
  const text = '订单消息加上优惠明细';
  const note = 'Preserve 用户修改';
  await backend.act({ type: 'memory', project, op: 'edit', id: 'm-144', text: note });
  const started = await backend.act({ type: 'start', project, text, who: 'native', mode: 'auto' });
  if (started.kind !== 'done' || !started.session) throw new Error('Expected a new task');
  const id = started.session;
  await backend.act({ type: 'message', id, text: '刚刚', queue: true });
  await backend.act({ type: 'memory', project, op: 'edit', id: 'm-144', text: 'Later edit' });
  vi.advanceTimersByTime(1000);
  const before = await backend.load('session', { id });
  setLanguage('en');
  const current = await backend.load('session', { id });
  expect(current.seq).toBe(before.seq);
  expect(current.data.name).toBe(text);
  expect(current.data.criteria[0]).toMatchObject({ name: text, from: 'Your request' });
  expect(current.data.carried.some(c => c.text === note)).toBe(true);
  expect(current.data.carried.some(c => c.kind === 'pack' && /compatibility/i.test(c.text))).toBe(true);
  expect(current.data.items[0]).toMatchObject({ kind: 'user', text });
  expect(current.data.items[1]).toMatchObject({ kind: 'text', text: expect.stringContaining('project structure') });
  expect(current.data.queued).toBe('刚刚');
  expect((await backend.load('projects', {})).data[0]?.sessions[0]).toMatchObject({ id, name: text });
  expect((await backend.load('home', { project: 'shop-admin' })).data.carried).toEqual([]);
  setLanguage('zh-CN');
  expect(await backend.load('session', { id })).toEqual(before);
  vi.advanceTimersByTime(7000);
  setLanguage('en');
  const done = (await backend.load('session', { id })).data;
  expect(done.items.at(-2)).toEqual({ kind: 'user', text: '刚刚' });
  expect(done.running).toBe(false);
  expect(done.queued).toBeUndefined();
});

test('the example prompt keeps its acceptance rules in either display language', async () => {
  const backend = new SampleBackend();
  const zh = (await backend.load('home', {})).data;
  setLanguage('en');
  const en = (await backend.load('home', { text: zh.sample })).data;
  expect(en.sample).toContain('discount_lines');
  expect(en.sample).not.toBe(zh.sample);
  expect(en.criteria.map(c => c.mark)).toEqual(zh.criteria.map(c => c.mark));
  expect(en.carried.map(c => c.kind)).toEqual(zh.carried.map(c => c.kind));
  setLanguage('zh-CN');
  expect((await backend.load('home', { text: en.sample })).data).toEqual(zh);
});

test('switching languages cannot bypass sandbox checks or reset the simulated results', async () => {
  const backend = new SampleBackend();
  const scene = 'sandbox';
  await backend.act({ type: 'setup', scene, op: 'retry' });
  await backend.act({ type: 'setup', scene, op: 'readonly' });
  const zh = await backend.load('setup', { scene });
  setLanguage('en');
  const en = (await backend.load('setup', { scene })).data;
  expect(en.notice).toContain('Check 1 failed');
  expect(en.reason).toContain('26100.9278');
  expect(en.checks.map(c => c.outcome)).toEqual(zh.data.checks.map(c => c.outcome));
  expect((await backend.act({ type: 'setup', op: 'start', scene })).kind).toBe('refused');
  const refusal = await backend.act({ type: 'choose', who: 'Codex' });
  expect(refusal).toEqual({ kind: 'refused', reason: { code: 'read_only', details: {} } });
  setLanguage('zh-CN');
  expect(await backend.act({ type: 'choose', who: 'Codex' })).toEqual(refusal);
  expect(await backend.load('setup', { scene })).toEqual(zh);
});

test('translated model reports retain manual addresses, evaluation and selected profile', async () => {
  const backend = new SampleBackend();
  const model = 'local-coder-14b';
  const address = '127.0.0.1:56789';
  await backend.act({ type: 'settings', op: 'select', model });
  await backend.act({ type: 'settings', op: 'address', model, address });
  await backend.act({ type: 'settings', op: 'retest', model });
  const zh = await backend.load('settings', {});
  setLanguage('en');
  const en = (await backend.load('settings', {})).data;
  expect(en.current).toBe(model);
  expect(en.models[1]).toMatchObject({ name: model, address, tested: 'Retested just now (demo)' });
  expect(en.models.map(m => m.results.filter(r => !r.failure).length)).toEqual([7, 5]);
  expect(JSON.stringify(en)).not.toMatch(/\p{Script=Han}/u);
  setLanguage('zh-CN');
  expect(await backend.load('settings', {})).toEqual(zh);
  expect((await new SampleBackend().load('settings', {})).data.current).not.toBe(model);
});
