// @vitest-environment node
import { afterEach, expect, test, vi } from 'vitest';
import type { ApprovalRequest } from '../domain/types';
import { setLanguage } from '../i18n';
import { SampleBackend } from './mock/sample';
import { connectPanel, serveWindows } from './windows';

const dispose: Array<() => void> = [];
afterEach(() => { dispose.splice(0).forEach(close => close()); setLanguage('system'); });

function panel() {
  const client = connectPanel();
  dispose.push(client.close);
  return client;
}

function answer(request: ApprovalRequest, allow = true) {
  return { type: 'approve', id: request.session, request: request.id, digest: request.digest, allow } as const;
}

test('panels starting before and after the host share its decision, including late joins', async () => {
  const tray = panel();
  const backend = new SampleBackend();
  const navigate = vi.fn();
  dispose.push(serveWindows(backend, navigate));
  const approval = panel();
  await vi.waitFor(() => expect(approval.getSnapshot()?.request).toBeTruthy());
  const prompt = approval.getSnapshot()!.request!;
  expect(tray.getSnapshot()?.request).toEqual(prompt);
  const changed = vi.fn();
  dispose.push(backend.follow(prompt.session, 0, changed));
  const act = vi.spyOn(backend, 'act');
  expect((await approval.backend.act({ ...answer(prompt), digest: 'changed' })).kind).toBe('stale');
  expect(await tray.backend.act({ type: 'interrupt', id: 'order' })).toEqual({
    kind: 'refused', reason: { code: 'main_window_required', details: {} },
  });
  expect(act).not.toHaveBeenCalled();
  expect((await approval.backend.act(answer(prompt))).kind).toBe('done');
  expect(changed).toHaveBeenCalledOnce();
  expect((await backend.load('session', { id: prompt.session })).data.items.at(-1)?.kind).toBe('text');
  const late = panel();
  for (const client of [tray, approval, late]) {
    await vi.waitFor(() => expect(client.getSnapshot()?.tasks.find(t => t.id === prompt.session)?.status).toBe('now'));
    expect(client.getSnapshot()?.request).toBeUndefined();
  }
  expect((await approval.backend.act(answer(prompt))).kind).toBe('stale');
  expect(act).toHaveBeenCalledOnce();

  tray.navigate('/session/unknown');
  tray.navigate('/session/order?scene=unsafe');
  tray.navigate('/session/order');
  await vi.waitFor(() => expect(navigate).toHaveBeenCalledExactlyOnceWith('/session/order'));
});

test('main-window updates reach the tray and read-only mode cannot be bypassed by approval', async () => {
  const backend = new SampleBackend();
  dispose.push(serveWindows(backend, vi.fn()));
  const client = panel();
  await vi.waitFor(() => expect(client.getSnapshot()?.request).toBeTruthy());
  const prompt = client.getSnapshot()!.request!;
  await backend.act({ type: 'setup', op: 'readonly', scene: 'sandbox' });
  await vi.waitFor(() => expect(client.getSnapshot()?.readOnly).toBe(true));
  expect(await client.backend.act(answer(prompt))).toEqual({
    kind: 'refused', reason: { code: 'read_only', details: {} },
  });
  expect(client.getSnapshot()?.request).toEqual(prompt);
  await backend.act(answer(prompt, false));
  await vi.waitFor(() => expect(client.getSnapshot()?.request).toBeUndefined());
  expect(client.getSnapshot()?.tasks.find(t => t.id === prompt.session)?.status).toBe('bad');
});

test('new and existing panels receive translated snapshots with the same pending approval', async () => {
  const backend = new SampleBackend();
  const act = vi.spyOn(backend, 'act');
  dispose.push(serveWindows(backend, vi.fn()));
  const approval = panel();
  const tray = panel();
  await vi.waitFor(() => expect(approval.getSnapshot()?.request).toBeTruthy());
  const initial = approval.getSnapshot()!.request!;
  setLanguage('en');
  const late = panel();
  for (const client of [approval, tray, late]) {
    await vi.waitFor(() => expect(client.getSnapshot()?.request?.task).toMatch(/^Upgrade tokio/));
    const next = client.getSnapshot()!.request!;
    expect(next).toMatchObject({ id: initial.id, session: initial.session, digest: initial.digest });
    expect(next.title).not.toBe(initial.title);
    expect(next.facts.filter(f => f.code).map(f => f.value)).toEqual(initial.facts.filter(f => f.code).map(f => f.value));
    expect(client.getSnapshot()?.tasks.find(task => task.id === initial.session)?.name).toBe(next.task);
  }
  setLanguage('zh-CN');
  await vi.waitFor(() => expect(tray.getSnapshot()?.request).toEqual(initial));
  expect(act).not.toHaveBeenCalled();
  expect((await approval.backend.act(answer(initial, false))).kind).toBe('done');
  expect(act).toHaveBeenCalledExactlyOnceWith(answer(initial, false));
  await vi.waitFor(() => expect(tray.getSnapshot()?.request).toBeUndefined());
});
