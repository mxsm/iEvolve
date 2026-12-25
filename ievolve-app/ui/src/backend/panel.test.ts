import { expect, test } from 'vitest';
import { SampleBackend } from './mock/sample';

test('all sample changes name a corresponding acceptance criterion', async () => {
  const backend = new SampleBackend();
  for (const id of ['order', 'tokio', 'pay', 'flag', 'export']) {
    const { data } = await backend.load('session', { id });
    expect(data.files.length).toBeGreaterThan(0);
    const recovery = data.items.find(item => item.kind === 'recovery');
    for (const file of [...data.files, ...(recovery?.recovery.files ?? [])]) {
      expect(data.criteria.some(c => file.why.includes(c.name)), file.name).toBe(true);
    }
  }
});

test('a comment on the last page of a large diff retains its location and reaches the conversation', async () => {
  const backend = new SampleBackend();
  const args = { id: 'order', scene: 'large', file: 0, offset: 4999, limit: 50 };
  const view = await backend.load('session', args);
  expect(view.data.files[0]?.count).toBe(5000);
  const action = { type: 'comment', ...args, text: '核对金额精度', line: 4999 } as const;
  expect((await backend.act({ ...action, line: 5000 })).kind).toBe('stale');
  expect((await backend.act(action)).kind).toBe('done');
  const { data } = await backend.load('diff', args);
  expect(data.total).toBe(5000);
  expect(data.rows).toHaveLength(1);
  expect(data.rows[0]).toMatchObject({ n: 5000, note: action.text });
  const result = await backend.load('session', args);
  expect(result.data.items.at(-1)).toMatchObject({
    kind: 'user', text: action.text, quote: { label: 'src/message/version.rs · 第 5000 行' },
  });
  expect((await backend.load('diff', { ...args, scene: undefined })).data.rows).toEqual([]);
});

test('normal diff comments reject gaps and context lines and persist on the selected change', async () => {
  const backend = new SampleBackend();
  const action = { type: 'comment', id: 'order', file: 1, line: 0, text: '加个例子' } as const;
  for (const line of [-1, 3, 4, 999]) expect((await backend.act({ ...action, line })).kind).toBe('stale');
  expect((await backend.act(action)).kind).toBe('done');
  const page = await backend.load('diff', { ...action, limit: 1, offset: 0 });
  expect(page.data.rows[0]?.note).toBe(action.text);
});

test.each(['pay', 'flag'])('interrupted choices for %s are one-shot and update the sidebar', async id => {
  for (const choice of [0, 1, 2]) {
    const backend = new SampleBackend();
    const action = { type: 'resolve', id, choice } as const;
    expect((await backend.act({ ...action, choice: 3 })).kind).toBe('stale');
    expect((await backend.act(action)).kind).toBe('done');
    expect((await backend.act(action)).kind).toBe('stale');
    const session = await backend.load('session', { id });
    expect(session.data.running).toBe(choice !== 2);
    expect(session.data.items.at(-1)?.kind).toBe('text');
    const projects = await backend.load('projects', {});
    const task = projects.data.flatMap(p => p.sessions).find(s => s.id === id);
    expect(task?.status).toBe(choice === 2 ? 'bad' : 'now');
  }
});
