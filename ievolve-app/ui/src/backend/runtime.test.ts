import { expect, test, vi } from 'vitest';
import { RuntimeBackend, type Invoke } from './runtime';
import { runtimePanel } from './runtime-panel';

test('only the dedicated reply command receives the four bound fields', async () => {
  const invoke = vi.fn<Invoke>().mockResolvedValue({ kind: 'stale' });
  const client = new RuntimeBackend(invoke);
  const answer = { id: 'task', request: 'req', digest: 'summary', allow: true };
  const forged = { ...answer, type: 'approve' as const, command: 'extra', claim: 'extra' };
  await client.act(forged);
  expect(invoke).toHaveBeenCalledExactlyOnceWith('approve', { answer });
});

test('a cancelled follower ignores an in-flight reply and an unsafe cursor never crosses IPC', async () => {
  let finish!: (value: unknown) => void;
  const pending = new Promise(resolve => { finish = resolve; });
  const invoke = vi.fn<Invoke>().mockReturnValue(pending);
  const client = new RuntimeBackend(invoke);
  const receive = vi.fn();
  expect(() => client.follow('s', 2 ** 53, receive)).toThrow();
  expect(invoke).not.toHaveBeenCalled();
  const stop = client.follow('s', 17, receive);
  stop();
  finish({ id: 's', seq: 18, kind: 'changed' });
  await pending;
  expect(invoke).toHaveBeenCalledExactlyOnceWith('follow_session', { id: 's', after: 17 });
  expect(receive).not.toHaveBeenCalled();
});

test('production panels query only Rust prompts and cannot send actions or consume broadcast state', async () => {
  const invoke = vi.fn<Invoke>().mockResolvedValue({ seq: 0, data: null });
  const panel = runtimePanel(invoke);
  try {
    await vi.waitFor(() => expect(panel.getSnapshot()?.tasks).toEqual([]));
    expect((await panel.backend.act({ type: 'interrupt', id: 's' })).kind).toBe('refused');
    await expect(panel.backend.load('projects', {})).rejects.toThrow();
    expect(invoke).toHaveBeenCalledExactlyOnceWith('load_view', { request: { view: 'approval' } });
  } finally { panel.close(); }
});

test('sample routes cannot reach the shell and bad sequences fail closed', async () => {
  const invoke = vi.fn<Invoke>().mockResolvedValue({ seq: 2 ** 53, data: [] });
  const client = new RuntimeBackend(invoke);
  await expect(client.load('projects', { scene: 'unsafe' })).rejects.toThrow();
  expect(invoke).toHaveBeenCalledExactlyOnceWith('load_view', { request: { view: 'projects' } });
});

test('the tray gets live status without project, history or action access', async () => {
  const invoke = vi.fn<Invoke>().mockImplementation(async (_cmd, { request }) => {
    const view = (request as { view: string }).view;
    if (view === 'tray') return { seq: 0, data: [{ id: 'live', name: 'session', project: 'cart', status: 'now', comparison: false }] };
    if (view === 'approval') return { seq: 0, data: null };
    throw new Error('unexpected view');
  });
  const panel = runtimePanel(invoke, 'tray');
  try {
    await vi.waitFor(() => expect(panel.getSnapshot()?.tasks[0]?.project).toBe('cart'));
    await expect(panel.backend.load('session', { id: 'live' })).rejects.toThrow();
    expect((await panel.backend.act({ type: 'interrupt', id: 'live' })).kind).toBe('refused');
    expect(invoke.mock.calls.map(([, args]) => (args.request as { view: string }).view).sort()).toEqual(['approval','tray']);
  } finally { panel.close(); }
});

test('the native connection adapter sends catalog choices and invalidates affected views', async () => {
  const invoke = vi.fn<Invoke>().mockImplementation(async cmd => cmd === 'act'
    ? { kind: 'stale' } : { seq: 0, data: [] });
  const client = new RuntimeBackend(invoke);
  const changed = vi.fn();
  const stop = client.onChanged(changed);
  try {
    await client.load('nativeConnections', { project: 'one', scene: 'ignored' });
    const action = { type: 'nativeConnection', provider: 'deepseek', op: 'test', revision: 'r', project: 'one' } as const;
    expect(await client.act(action)).toEqual({ kind: 'stale' });
    expect(invoke).toHaveBeenCalledWith('load_view', { request: { view: 'nativeConnections', args: { project: 'one' } } });
    expect(invoke).toHaveBeenCalledWith('act', { action });
    for (const view of ['nativeConnections', 'projectSettings', 'projectAccess', 'session', 'home']) {
      expect(changed).toHaveBeenCalledWith(view);
    }
  } finally { stop(); }
});
