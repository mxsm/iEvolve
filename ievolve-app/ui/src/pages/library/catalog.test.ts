import { expect, test } from 'vitest';
import type { MonitorTask } from '../../domain/monitor';
import type { Project } from '../../domain/types';
import { tr } from '../../i18n';
import { activity, entries, inSession, matches } from './catalog';

const projects: Project[] = [
  { name: 'Orders', sessions: [
    { id: 'id1', name: 'First', when: '2026-12-24T12:00:00.003Z', status: 'ask' },
    { id: 'id2', name: 'Second', status: 'done', route: '/monitor/compare' },
  ] },
  { name: 'Checkout', sessions: [
    { id: 'id3', name: 'Third', when: '2026-12-24T12:00:00.004Z', status: 'idle' },
  ] },
];
const task: MonitorTask = {
  id: 'id1', name: 'First', who: 'Codex', caption: 'Bug <input> 全国', status: 'done',
  doing: '', used: '', total: 0, points: [], route: '/session/id1',
};

test('joins by opaque session key, keeps current activity and orders recent journals first', () => {
  const rows = entries(projects, [task, { ...task, id: 'id3', status: 'bad', caption: undefined }, { ...task, id: 'deleted' }]);
  expect(rows.map(r => [r.id, r.title, r.status, r.url])).toEqual([
    ['id3', 'Third', 'bad', '#/session/id3'],
    ['id1', 'Bug <input> 全国', 'ask', '#/session/id1'],
    ['id2', 'Second', 'done', '#/monitor/compare'],
  ]);
  expect(inSession(rows[1]!, '全国 ｂｕｇ   OrDERS  ID１   Codex')).toBe(true);
  expect(inSession(rows[0]!, '全国')).toBe(false);
  expect(inSession(rows[2]!, '')).toBe(true);
  expect(matches('   [*', 'literal [*')).toBe(true);
  expect(projects[0]!.sessions[0]!.name).toBe('First');
});

test('formats the activity using the clock and leaves unavailable or legacy timestamps alone', () => {
  const now = Date.parse('2026-12-24T12:00:00.000Z');
  expect(activity('2026-12-24T11:59:59.999Z', now)).toBe(tr('nav.activeNow'));
  expect(activity('2026-12-24T11:08:56.000Z', now)).toBe(tr('nav.activeMinutes', { count: 51 }));
  expect(activity('2025-01-20T00:00:00.000Z', now)).toContain('2025');
  expect(activity('2026-70-00TZ', now)).toBe('2026-70-00TZ');
  expect(activity(undefined, now)).toBeUndefined();
});
