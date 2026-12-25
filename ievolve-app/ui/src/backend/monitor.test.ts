import { expect, test, vi } from 'vitest';
import { SampleBackend } from './mock/sample';

async function verifyTasks(backend: SampleBackend) {
  const { data: overview } = await backend.load('overview', {});
  const { data: projects } = await backend.load('projects', {});
  const entries = projects.flatMap(project => project.sessions);
  expect(overview.waiting).toBe(entries.filter(entry => entry.status === 'ask').length);
  expect(overview.running).toBe(entries.filter(entry => entry.status === 'now').length);
  expect(overview.tasks).toHaveLength(entries.filter(entry => entry.status !== 'done').length);
  for (const task of overview.tasks) {
    expect(entries).toContainEqual(expect.objectContaining({ id: task.id, status: task.status }));
    expect(task.points.length).toBeGreaterThan(1);
    for (const [i, point] of task.points.entries()) {
      expect(point.x).toBeGreaterThan(task.points[i - 1]?.x ?? -1);
      expect(point.passed).toBeGreaterThanOrEqual(0);
      expect(point.passed).toBeLessThanOrEqual(task.total);
    }
    if (task.route === '/monitor/compare') continue;
    const { data } = await backend.load('session', { id: task.id });
    expect(data.running).toBe(task.status === 'now');
    expect(data.checks.total).toBe(task.total);
    expect(data.checks.passed).toBe(task.points.at(-1)?.passed);
  }
  return overview;
}

test('the timeline preserves regressions and follows approvals, recovery, interrupts and choices', async () => {
  const backend = new SampleBackend();
  const refresh = vi.fn();
  backend.onChanged(refresh);
  const initial = await verifyTasks(backend);
  expect(initial.tasks.some(({ points }) => points.some((p, i) => (points[i - 1]?.passed ?? 0) > p.passed))).toBe(true);
  const { data } = await backend.load('session', { id: 'tokio' });
  const prompt = data.items.find(item => item.kind === 'approval');
  if (!prompt) throw new Error('Expected an approval card');
  const { request } = prompt;
  await backend.act({ type: 'approve', id: data.id, request: request.id, digest: request.digest, allow: true });
  expect(refresh).toHaveBeenCalledWith('overview');
  const allowed = await verifyTasks(backend);
  expect(allowed.running).toBe(initial.running + 1);
  expect(allowed.waiting).toBe(initial.waiting - 1);
  await backend.act({ type: 'resolve', id: 'pay', choice: 0 });
  expect((await verifyTasks(backend)).running).toBe(allowed.running + 1);
  await backend.act({ type: 'interrupt', id: 'order' });
  expect((await verifyTasks(backend)).running).toBe(allowed.running);
  expect((await backend.act({ type: 'choose', who: 'missing' })).kind).toBe('refused');
  const choice = { type: 'choose', who: 'Codex' } as const;
  expect((await backend.act(choice)).kind).toBe('done');
  expect((await backend.act(choice)).kind).toBe('stale');
  expect((await backend.load('compare', {})).data.selected).toBe(choice.who);
  expect((await verifyTasks(backend)).waiting).toBe(allowed.waiting - 1);
  expect((await new SampleBackend().load('compare', {})).data.selected).toBeUndefined();
});

test('delivery tracks the actual criteria for the task without attaching unrelated edits', async () => {
  const backend = new SampleBackend();
  const { data: before } = await backend.load('session', { id: 'order' });
  const index = before.items.findIndex(item => item.kind === 'memory');
  await backend.act({ type: 'skipMemory', id: before.id, index });
  const { data: changed } = await backend.load('session', { id: before.id });
  const { data: report } = await backend.load('delivery', {});
  expect(report.items.map(item => item.name)).toEqual(changed.criteria.map(c => c.name));
  for (const item of report.items) {
    expect(item.files.length).toBeGreaterThan(0);
    expect(item.proof.length).toBeGreaterThan(0);
    expect(item.files.map(file => file.name)).not.toContain(report.extra.name);
  }
});
