import { useState } from 'react';
import { href } from '../../app/routes';
import { useView } from '../../backend/context';
import { Icon, Mark } from '../../components/ui';
import type { ReaderSummary } from '../../domain/generated';
import { useT } from '../../i18n';
import { getLocale } from '../../i18n/language';
import { TaskPill, TaskRail } from './TaskRail';

const states = {
  running: ['now', 'monitor.readerRunning'], completed: ['ok', 'monitor.readerCompleted'],
  failed: ['bad', 'monitor.readerFailed'], cancelled: ['idle', 'monitor.readerCancelled'],
  interrupted: ['bad', 'monitor.readerInterrupted'], stale: ['idle', 'monitor.readerStale'],
  unconfirmed: ['idle', 'monitor.readerUnconfirmed'],
} as const;

function Usage({ readers }: { readers: ReaderSummary[] }) {
  const t = useT();
  const keys = [
    ['requests', 'monitor.readerRequests'], ['input', 'monitor.readerInput'],
    ['output', 'monitor.readerOutput'], ['usdMicros', 'monitor.readerCost'],
  ] as const;
  return <dl className="reader-usage">{keys.map(([key, label]) => {
    const value = readers.reduce((total, row) => total + BigInt(row[key]), 0n);
    const text = key === 'usdMicros' ? (Number(value) / 1e6).toLocaleString(getLocale(), {
      minimumFractionDigits: 2, maximumFractionDigits: 6,
    }) : value.toLocaleString(getLocale());
    return <div key={key}><dt>{t(label)}</dt><dd>{text}</dd></div>;
  })}</dl>;
}

export function Subtasks({ initial, revision }: { initial?: string; revision?: string }) {
  const t = useT();
  const { snapshot, error } = useView('overview', {}, revision);
  const [chosen, select] = useState(initial);
  if (!snapshot) return <main className="state-page" role="status">{error ?? t('common.loading')}</main>;
  const tasks = snapshot.data.tasks.filter(task => task.route !== '/monitor/compare');
  const current = tasks.find(task => task.id === chosen) ?? tasks.find(task => task.readers?.length) ?? tasks[0];
  if (!current) return <main className="state-page"><Icon name="stack" size={32}/>{t('monitor.noRecords')}</main>;
  const readers = current.readers ?? [];
  return <main className="page reader-page">
    <div className="record-layout">
      <TaskRail title={t('monitor.localTasks')} selected={current.id} select={select}
        entries={tasks.map(task => ({ ...task, task: task.caption || task.name,
          hint: task.readers?.length ? t('monitor.readerCount', { value: task.readers.length }) : task.project }))}/>
      <section key={current.id} className="record-details">
        <div className="record-heading">
          <h2>{current.caption || current.name}</h2><TaskPill status={current.status}/>
        </div>
        <p className="record-origin">{[current.project, current.who, t('monitor.readerHeading')].filter(Boolean).join('  ·  ')}</p>
        <h3>{t('monitor.readerActivity')}</h3>
        {readers.length === 0 && <p className="reader-empty mute"><Icon name="stack" size={26}/>{t('monitor.readerEmpty')}</p>}
        {readers.map((reader, index) => {
          const [mark, label] = states[reader.state];
          return <details className="reader-item" key={index}>
            <summary>
              <Mark kind={mark} size={19}/>
              <span>{t('monitor.readerName', { value: index + 1 })}</span>
              <span className="mute">{t(label)}</span><Icon name="right" size={16}/>
            </summary>
            <Usage readers={[reader]}/>
            <p className="small mute">{t('monitor.readerInfo')}</p>
          </details>;
        })}
        {readers.length > 0 && <>
          <h3>{t('monitor.readerUsage')}</h3>
          <Usage readers={readers}/>
          <p className="small mute">{t('monitor.readerTip')}</p>
        </>}
        <div className="section-actions">
          <a href={href('/monitor')} className="section-link">{t('monitor.backOverview')}<Icon name="right" size={16}/></a>
          <a className="btn primary" href={href(current.route)}>{t('monitor.openTask')}</a>
        </div>
      </section>
    </div>
  </main>;
}
