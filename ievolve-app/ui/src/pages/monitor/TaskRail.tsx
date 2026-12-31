import { RecordList } from '../../components/RecordList';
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
  const format = new Intl.DateTimeFormat(getLocale(), { month: 'short', day: 'numeric' });
  return <RecordList title={title} entries={entries} selected={selected} select={select}>
    {({ task, status, when, project, hint }) => <>
        <span className="record-list-title"><bdi className="clip" title={task}>{task}</bdi>
          {when && Number.isFinite(Date.parse(when)) && <time className="small" dateTime={when}>{format.format(Date.parse(when))}</time>}
        </span>
        <span className="record-list-meta small"><TaskPill status={status}/>
          <span className="clip" title={project}>{hint ?? project}</span>
        </span>
    </>}
  </RecordList>;
}
