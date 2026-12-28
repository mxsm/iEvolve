import { afterEach, expect, test, vi } from 'vitest';
import type { Action, Backend } from './contract';
import { SampleBackend } from './mock/sample';
import { RuntimeBackend } from './runtime';

function contract(create: () => Backend) {
  test('forgetting a project removes only that entry and cannot be applied twice', async () => {
    const backend = create();
    const { data } = await backend.load('projects', {});
    const project = data[0];
    if (!project) throw new Error('Expected a recent project');
    const action = { type: 'forgetProject', id: project.id ?? project.name } as const;
    expect(await backend.act(action)).toEqual({ kind: 'done' });
    expect((await backend.load('projects', {})).data).toEqual(data.slice(1));
    expect(await backend.act(action)).toEqual({ kind: 'stale' });
  });

  async function request(backend: Backend): Promise<Extract<Action, { type: 'approve' }>> {
    const { data } = await backend.load('session', { id: 'tokio' });
    const item = data.items.find(item => item.kind === 'approval');
    if (!item) throw new Error('Expected a pending request');
    return { type: 'approve', id: data.id, request: item.request.id, digest: item.request.digest, allow: true };
  }

  test('a snapshot plus replay covers the subscription race and snapshots are isolated', async () => {
    const backend = create();
    const before = await backend.load('session', { id: 'tokio' });
    const action = await request(backend);
    expect(await backend.act(action)).toEqual({ kind: 'done' });
    const receive = vi.fn();
    const off = backend.follow(action.id, before.seq, receive);
    await vi.waitFor(() => expect(receive).toHaveBeenCalledExactlyOnceWith({ id: 'tokio', seq: before.seq + 1, kind: 'changed' }));
    expect(before.data.items.at(-1)?.kind).toBe('approval');
    const after = await backend.load('session', { id: action.id });
    expect(after.seq).toBe(before.seq + 1);
    expect(after.data.items.at(-1)?.kind).toBe('text');
    backend.follow(action.id, after.seq, receive)();
    expect(receive).toHaveBeenCalledOnce();
    off();
  });

  test('refused, forged, outdated and repeated requests cannot change state', async () => {
    const backend = create();
    const action = await request(backend);
    const receive = vi.fn();
    const stop = backend.follow(action.id, 0, receive);
    const other = vi.fn();
    const stopOther = backend.follow('order', 0, other);
    expect((await backend.act({ ...action, id: 'missing' })).kind).toBe('refused');
    expect((await backend.act({ ...action, request: 'old' })).kind).toBe('stale');
    expect((await backend.act({ ...action, digest: 'different' })).kind).toBe('stale');
    expect(receive).not.toHaveBeenCalled();
    await backend.act({ ...action, allow: false });
    expect((await backend.act(action)).kind).toBe('stale');
    await vi.waitFor(() => expect(receive).toHaveBeenCalledOnce());
    expect(other).not.toHaveBeenCalled();
    stopOther();
    stop();
    expect((await create().load('session', { id: 'tokio' })).seq).toBe(0);
  });

  test('large payloads use bounded pages with a total and a stable offset', async () => {
    const backend = create();
    const args = { id: 'order', file: 0, limit: 2, offset: 0 };
    const { data } = await backend.load('session', args);
    expect(data).not.toHaveProperty('output');
    expect(data.files[0]).not.toHaveProperty('lines');
    const first = await backend.load('diff', args);
    const next = await backend.load('diff', { ...args, offset: 2 });
    expect(first.data.total).toBe(data.files[0]?.count);
    expect(first.data.rows).toHaveLength(2);
    expect(next.data.rows[0]?.n).toBe((first.data.rows[1]?.n ?? 0) + 1);
    expect((await backend.load('output', { ...args, offset: 500 })).data.rows).toEqual([]);
    expect((await backend.load('log', { ...args, id: 'pay' })).data.rows).toHaveLength(2);
    await expect(backend.load('output', { ...args, limit: 501 })).rejects.toThrow();
  });
}
contract(() => new SampleBackend());

// Exercise the same client contract over a deterministic IPC peer. Real
// command routing, storage and window grants are tested in Rust and WebView2.
contract(() => {
  const peer = new SampleBackend();
  return new RuntimeBackend(async (command, args) => {
    if (command === 'load_view') {
      const request = args.request as { view: 'projects' | 'session' | 'diff' | 'output' | 'log'; args?: { id: string } };
      if (request.view === 'projects') return peer.load('projects', {});
      if (!request.args) throw new Error('Expected session arguments');
      return peer.load(request.view, request.args);
    }
    if (command === 'approve') {
      const answer = args.answer as Extract<Action, { type: 'approve' }>;
      return peer.act({ ...answer, type: 'approve' });
    }
    if (command === 'act') {
      const action = args.action as Action;
      expect(action.type).not.toBe('approve');
      return peer.act(action);
    }
    if (command !== 'follow_session') throw new Error('unknown command');
    const id = String(args.id);
    const { seq } = await peer.load('session', { id });
    return seq > Number(args.after) ? { id, kind: 'changed', seq } : null;
  });
});

afterEach(() => { vi.useRealTimers(); });

test('home preview and started task agree, with project-local recalled memories', async () => {
  vi.useFakeTimers();
  const backend = new SampleBackend();
  const { data: home } = await backend.load('home', {});
  const { data: other } = await backend.load('home', { project: 'infra-tools', text: home.sample });
  expect(home.carried.length).toBeGreaterThan(0);
  expect(other.carried).toEqual([]);
  const result = await backend.act({ type: 'start', project: 'shop-core', text: home.sample, mode: 'read', who: 'codex' });
  if (result.kind !== 'done' || !result.session) throw new Error('Expected a new session');
  const id = result.session;
  const { data } = await backend.load('session', { id });
  expect(data).toMatchObject({ who: 'codex', mode: 'read', running: true, carried: home.carried });
  expect(data.criteria.map(c => c.name)).toEqual(home.criteria.map(c => c.name));
  expect((await backend.load('projects', {})).data[0]?.sessions[0]).toMatchObject({ id, status: 'now' });
  const stream = vi.fn();
  const stop = backend.follow(id, 1, stream);
  vi.advanceTimersByTime(1000);
  expect(stream).toHaveBeenCalledTimes(2);
  const partial = await backend.load('session', { id });
  expect(partial.data.items.at(-1)).not.toEqual(data.items.at(-1));
  expect(partial.data.running).toBe(true);
  await backend.act({ type: 'message', id, text: '补充说明', queue: true });
  expect((await backend.load('session', { id })).data.queued).toBe('补充说明');
  vi.runAllTimers();
  const final = await backend.load('session', { id });
  expect(final.data.items).toContainEqual({ kind: 'user', text: '补充说明' });
  expect(final.data.queued).toBeUndefined();
  expect(final.data.running).toBe(false);
  expect((await backend.load('projects', {})).data[0]?.sessions[0]?.status).toBe('done');
  stop();
});

test('sending immediately and interrupting cancels outstanding replies without dropping history', async () => {
  vi.useFakeTimers();
  const backend = new SampleBackend();
  const id = 'order';
  const before = await backend.load('session', { id });
  await backend.act({ type: 'queue', id, send: true });
  await backend.act({ type: 'message', id, text: '先做兼容性测试', queue: false });
  vi.advanceTimersByTime(500);
  await backend.act({ type: 'interrupt', id });
  const stopped = await backend.load('session', { id });
  expect(stopped.data.running).toBe(false);
  expect(stopped.data.items).toContainEqual({ kind: 'user', text: before.data.queued });
  expect(stopped.data.items).toContainEqual({ kind: 'user', text: '先做兼容性测试' });
  expect(stopped.data.items.at(-1)).toMatchObject({ text: expect.stringContaining('已中断') });
  vi.runAllTimers();
  expect(await backend.load('session', { id })).toEqual(stopped);
});

test('ignoring a recalled memory removes only its associated criterion for this session', async () => {
  const backend = new SampleBackend();
  const id = 'order';
  const { data } = await backend.load('session', { id });
  const index = data.items.findIndex(i => i.kind === 'memory');
  await backend.act({ type: 'skipMemory', id, index });
  const updated = await backend.load('session', { id });
  expect(updated.data.items[index]?.kind).toBe('text');
  expect(updated.data.checks.total).toBe(data.checks.total - 1);
  expect(updated.data.carried.length).toBe(data.carried.length - 1);
  expect((await backend.act({ type: 'skipMemory', id, index })).kind).toBe('stale');
  expect((await backend.load('home', {})).data.carried).toHaveLength(4);
});
