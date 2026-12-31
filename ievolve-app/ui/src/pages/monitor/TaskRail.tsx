import { useLayoutEffect, useRef } from 'react';
import type { Status } from '../../domain/generated';
import { Icon, Mark } from '../../components/ui';
import { useT } from '../../i18n';
import { getLocale } from '../../i18n/language';

export const labels = {
  idle: 'common.statusStopped', now: 'common.statusNow', ask: 'common.statusAsk',
  bad: 'nav.bad', term: 'monitor.fromTerminal', done: 'nav.completed',
} as const;

export function TaskPill({ status }: { status: Status }) {
  const t = useT();
  return <span className="task-pill" data-state={status}>
    {status === 'term' ? <Icon name="terminal" size={15}/> : <Mark kind={status === 'done' ? 'ok' : status} size={15}/>}
    {t(labels[status])}
  </span>;
}

type Entry = { id: string; task: string; project?: string; status: Status; when?: string; hint?: string };
export function TaskRail({ title, entries, selected, select }: {
  title: string; entries: Entry[]; selected: string; select: (id: string) => void;
}) {
  const list = useRef<HTMLDivElement>(null);
  const format = new Intl.DateTimeFormat(getLocale(), { month: 'short', day: 'numeric' });
  useLayoutEffect(() => {
    const el = list.current;
    const active = el?.querySelector<HTMLButtonElement>('[aria-pressed=true]');
    if (!el || !active) return;
    const bounds = el.getBoundingClientRect();
    const rect = active.getBoundingClientRect();
    if (rect.top < bounds.top) el.scrollTop -= bounds.top - rect.top;
    if (rect.bottom > bounds.bottom) el.scrollTop += rect.bottom - bounds.bottom;
  }, [selected]);
  return <section className="task-rail" aria-label={title}>
    <h2 className="h2">{title}</h2>
    <div className="scroll" ref={list} onKeyDown={event => {
      if (event.altKey || event.metaKey || event.ctrlKey || event.nativeEvent.isComposing) return;
      const at = entries.findIndex(row => row.id === selected);
      const next = { ArrowUp: at - 1, ArrowDown: at + 1, Home: 0, End: entries.length - 1 }[event.key];
      if (next === undefined) return;
      event.preventDefault();
      const row = entries[next];
      if (!row) return;
      select(row.id);
      event.currentTarget.querySelectorAll('button')[next]?.focus();
    }}>
      {entries.map(({ id, task, status, when, project, hint }) => <button key={id} aria-pressed={selected === id}
        tabIndex={(selected || entries[0]?.id) === id ? 0 : -1} onClick={() => select(id)}>
        <span className="task-rail-title"><bdi className="clip" title={task}>{task}</bdi>
          {when && Number.isFinite(Date.parse(when)) && <time className="small" dateTime={when}>{format.format(Date.parse(when))}</time>}
        </span>
        <span className="task-rail-meta small"><TaskPill status={status}/>
          <span className="clip" title={project}>{hint ?? project}</span>
        </span>
      </button>)}
    </div>
  </section>;
}
