import { afterEach, expect, test } from 'vitest';
import { setLanguage } from '../../i18n/language';
import { SampleBackend } from './sample';
import { localizeSession, localizedPreflight, SESSIONS, TOKIO_APPROVAL } from './sessions';

afterEach(() => setLanguage('system'));

const han = /\p{Script=Han}/u;

test('English sample text covers every task while raw commands, diffs and logs stay intact', () => {
  setLanguage('en');
  expect(JSON.stringify(localizedPreflight())).not.toMatch(han);
  expect(localizedPreflight('zh-CN').sample).toContain('订单消息');
  for (const original of Object.values(SESSIONS)) {
    const copy = localizeSession(original);
    expect(copy.id).toBe(original.id);
    expect(copy.project).toBe(original.project);
    expect(copy.output).toEqual(original.output);
    expect(copy.log).toEqual(original.log);
    expect(copy.commands.map(c => c.cmd)).toEqual(original.commands.map(c => c.cmd));
    expect(copy.files.map(f => f.lines.map(l => l.text))).toEqual(original.files.map(f => f.lines.map(l => l.text)));
    const labels = JSON.stringify(copy, (key, value) => ['lines', 'output', 'log'].includes(key) ? undefined : value);
    expect(labels, copy.id).not.toMatch(han);
  }
});

test.each([true, false])('approval retains its identity and command state after the decision (%s)', async allow => {
  const backend = new SampleBackend();
  const read = async () => (await backend.load('session', { id: 'tokio' })).data;
  setLanguage('en');
  const approval = (await read()).items.find(i => i.kind === 'approval')!.request;
  expect(approval).toMatchObject({ id: TOKIO_APPROVAL.id, digest: TOKIO_APPROVAL.digest, session: 'tokio', task: 'Upgrade tokio' });
  expect(approval.facts[0]).toEqual({ label: 'Run', value: 'cargo fetch', code: true });
  setLanguage('zh-CN');
  expect((await read()).items.find(i => i.kind === 'approval')?.request).toEqual(TOKIO_APPROVAL);
  await backend.act({ type: 'approve', id: approval.session, request: approval.id, digest: approval.digest, allow });
  setLanguage('en');
  const result = await read();
  expect(result.items.some(i => i.kind === 'approval')).toBe(false);
  expect(result.commands[1]?.result).toBe(allow ? 'Downloading dependencies' : 'Denied');
  expect(JSON.stringify(result.items)).not.toMatch(han);
});

test('user messages, queued text and comments identical to samples are never translated', async () => {
  const backend = new SampleBackend();
  const id = 'order';
  const read = async () => (await backend.load('session', { id })).data;
  const text = '更新记录里也写一条';
  await backend.act({ type: 'message', id, text, queue: true });
  setLanguage('en');
  expect((await read()).queued).toBe('Add a changelog entry too\n' + text);
  setLanguage('zh-CN');
  expect((await read()).queued).toBe(text + '\n' + text);
  await backend.act({ type: 'queue', id, send: false });
  await backend.act({ type: 'message', id, text, queue: true });
  const note = '2.4.0 抽成常量，别处也要用';
  const page = async () => (await backend.load('diff', { id, file: 0, offset: 0, limit: 8 })).data;
  const line = (await page()).rows.findIndex(row => row.note === note);
  setLanguage('en');
  expect((await page()).rows[line]?.note).toContain('constant');
  await backend.act({ type: 'comment', id, file: 0, line, text: note });
  expect((await page()).rows[line]?.note).toBe(note);
  expect((await read()).queued).toBe(text);
  expect((await read()).items.at(-1)).toMatchObject({ text: note, quote: { label: 'src/message/version.rs · Line 20' } });
  await backend.act({ type: 'message', id, text, queue: false });
  await backend.act({ type: 'interrupt', id });
  expect((await read()).items).toContainEqual({ kind: 'user', text });
  expect((await read()).items.at(-1)).toMatchObject({ text: 'Interrupted. Conversation history kept.' });
  setLanguage('zh-CN');
  expect((await page()).rows[line]?.note).toBe(note);
  expect((await read()).items.at(-1)).toMatchObject({ text: '已中断，保留已有对话。' });
});

test('monitor evidence and decisions keep their identities after a language change', async () => {
  const backend = new SampleBackend();
  const delivery = async () => (await backend.load('delivery', {})).data;
  const initial = await delivery();
  setLanguage('en');
  const english = await delivery();
  expect(english.items.map(item => item.proof.length)).toEqual(initial.items.map(item => item.proof.length));
  expect(english.items.map(item => item.files.map(f => f.name))).toEqual(initial.items.map(item => item.files.map(f => f.name)));
  expect(JSON.stringify((await backend.load('overview', {})).data)).not.toMatch(han);
  const comparison = (await backend.load('compare', {})).data;
  expect(JSON.stringify(comparison)).not.toMatch(han);
  await backend.act({ type: 'choose', who: 'Native kernel' });
  expect((await backend.load('compare', {})).data.selected).toBe('Native kernel');
  await backend.act({ type: 'skipMemory', id: 'order', index: 2 });
  expect((await delivery()).items).toHaveLength(initial.items.length - 1);
  setLanguage('zh-CN');
  expect((await backend.load('compare', {})).data.selected).toBe('原生内核');
  expect((await delivery()).items).toHaveLength(initial.items.length - 1);
});

test.each(['pay', 'flag'])('all recovery results for %s follow the display language', async id => {
  for (const choice of [0, 1, 2]) {
    const backend = new SampleBackend();
    await backend.act({ type: 'resolve', id, choice });
    setLanguage('en');
    const session = (await backend.load('session', { id })).data;
    expect(JSON.stringify(session)).not.toMatch(han);
    setLanguage('zh-CN');
    expect((await backend.load('session', { id })).data.note).toMatch(han);
  }
});
