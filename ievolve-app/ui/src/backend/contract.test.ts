import { expect, test, vi } from 'vitest';
import type { Action, Backend } from './contract';
import { SampleBackend } from './mock/sample';

function contract(create: () => Backend) {
  async function request(backend: Backend): Promise<Action> {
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
    expect(receive).toHaveBeenCalledExactlyOnceWith({ id: 'tokio', seq: before.seq + 1, kind: 'changed' });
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
    backend.follow('order', 0, other);
    expect((await backend.act({ ...action, id: 'missing' })).kind).toBe('refused');
    expect((await backend.act({ ...action, request: 'old' })).kind).toBe('stale');
    expect((await backend.act({ ...action, digest: 'different' })).kind).toBe('stale');
    expect(receive).not.toHaveBeenCalled();
    await backend.act({ ...action, allow: false });
    expect((await backend.act(action)).kind).toBe('stale');
    expect(receive).toHaveBeenCalledOnce();
    expect(other).not.toHaveBeenCalled();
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
