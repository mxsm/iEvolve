import { useEffect, useMemo, useState } from 'react';
import { href } from '../../app/routes';
import { useView } from '../../backend/context';
import type { MonitorTask } from '../../domain/monitor';
import type { Project, SessionSummary, Status } from '../../domain/types';
import { formatDate, formatTime, tr } from '../../i18n';

export const statusLabel = {
  ask: 'nav.historyWaiting', now: 'nav.historyRunning', bad: 'nav.historyFailed',
  idle: 'nav.historyStopped', done: 'nav.historyCompleted', term: 'nav.historyTerminal',
} as const satisfies Record<Status, string>;

export const projectId = (project: Project) => project.id ?? project.name;

function timestamp(value?: string) {
  if (!value || !/^\d{4}-\d{2}-\d{2}T.*Z$/.test(value)) return undefined;
  const ms = Date.parse(value);
  return Number.isFinite(ms) ? ms : undefined;
}

export function activity(value: string | undefined, now: number) {
  const ms = timestamp(value);
  if (ms === undefined) return value;
  const date = new Date(ms);
  const age = (now - ms) / 60_000;
  if (age >= 0 && age < 1) return tr('nav.activeNow');
  if (age >= 1 && age < 60) return tr('nav.activeMinutes', {count: Math.floor(age)});
  if (date.toDateString() === new Date(now).toDateString()) return formatTime(date);
  return formatDate(date, { month: 'short', day: 'numeric', year: date.getFullYear() !== new Date(now).getFullYear() ? 'numeric' : undefined });
}

export function useMinute() {
  const [now, tick] = useState(Date.now);
  useEffect(() => {
    const handle = setInterval(() => tick(Date.now()), 60_000);
    return () => clearInterval(handle);
  }, []);
  return now;
}

export function matches(query: string, ...fields: string[]) {
  if (!query.trim()) return true;
  const normalize = (s: string) => s.normalize('NFKC').toLowerCase();
  const text = normalize(fields.join(' '));
  return normalize(query).trim().split(/\s+/).every(token => text.includes(token));
}

export type Row = {
  id: string; project: Project; session: SessionSummary; title: string;
  who: string; status: Status; url: string; modified?: number;
};

export function entries(projects: Project[], tasks: MonitorTask[] = []): Row[] {
  const byID = new Map(tasks.map(task => [task.id, task]));
  return projects.flatMap(project => project.sessions.map(session => {
    const task = byID.get(session.id);
    // Current activity takes precedence over an older verification snapshot.
    const status = session.status === 'idle' && (task?.status === 'bad' || task?.status === 'done')
      ? task.status : session.status;
    return {
      id: session.id, project, session, title: task?.caption || session.name,
      who: task?.who ?? '', status, modified: timestamp(session.when),
      url: href(session.route ?? `/session/${session.id}`),
    };
  })).sort((a, b) => (b.modified ?? -1) - (a.modified ?? -1));
}

export function inSession(row: Row, query: string) {
  return matches(query, row.title, row.session.name, row.project.name, row.who, row.id, tr(statusLabel[row.status]));
}

export function useLibrary(projects: Project[]) {
  // Open journals only while the library is visible. Avoid a second project or session cache.
  const revision = JSON.stringify(projects.map(p => [projectId(p), p.available, p.sessions.map(s => [s.id, s.status, s.revision])]));
  const { snapshot, error } = useView('overview', {}, revision);
  const rows = useMemo(() => entries(projects, snapshot?.data?.tasks), [projects, snapshot]);
  return { rows, partial: !!error || !!snapshot?.data?.recorded?.unavailable };
}
