import { useRef, useState } from 'react';
import { href } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { Button, ChoiceMenu, Icon, Mark } from '../../components/ui';
import type { MonitorTask, Overview as Summary, TrailPoint } from '../../domain/monitor';
import { refusalText, useT } from '../../i18n';
import { StopTurn } from '../session/StopTurn';
import { labels, TaskPill } from './TaskRail';
import './overview.css';

function regression(points: TrailPoint[], i: number) {
  return Math.max(0, (points[i - 1]?.passed ?? 0) - (points[i]?.passed ?? 0));
}

function height(passed: number, total: number) {
  return 100 * (1 - passed / Math.max(1, total));
}

function stepPath(points: Array<{ x: number; y: number }>) {
  return points.map(({ x, y }, i) => i ? 'H' + x + 'V' + y : 'M' + x + ' ' + y).join(' ');
}

/** All task rows use the same time axis. The detail below expands one task's range. */
function Sparkline({ task }: { task: MonitorTask }) {
  const points = task.points.map(p => ({ x: p.x * 2, y: height(p.passed, task.total) }));
  const end = points.at(-1);
  return <span className="overview-spark" aria-hidden="true">
    <svg viewBox="0 0 100 100" preserveAspectRatio="none">
      <path d={'M' + (points[0]?.x ?? 0) + ' 0H100'} className="overview-guide"/>
      {end && <path d={'M' + end.x + ' ' + end.y + 'H100'} className="overview-guide"/>}
      {end && <path className="overview-area" d={stepPath(points) + 'V100H' + points[0]!.x + 'Z'}/>}
      <path d={stepPath(points)} className="overview-line"/>
    </svg>
    {end && <span className="overview-end" style={{ left: end.x + '%', top: end.y + '%' }}/>}
  </span>;
}

function Timeline({ task }: { task: MonitorTask }) {
  const t = useT();
  const { points, total } = task;
  const [chosen, choose] = useState<number>();
  const first = points[0];
  const last = points.at(-1);
  if (!first || !last) return <section className="overview-detail card">
    <div><h2 className="h2">{task.name}</h2><p className="mute">{t('monitor.noRecords')}</p></div>
    <TaskLinks task={task}/>
  </section>;
  const selected = chosen ?? points.findIndex((_, i) => regression(points, i) > 0);
  const index = points[selected] ? selected : points.length - 1;
  const point = points[index]!;
  const lost = regression(points, index);
  // Reserve space at each stop so adjacent or simultaneous events remain clickable.
  const coords = points.map((p, i) => {
    const ordinal = i / Math.max(1, points.length - 1);
    const time = last.x === first.x ? ordinal : (p.x - first.x) / (last.x - first.x);
    return { x: (time + ordinal) * 50, y: height(p.passed, total) };
  });
  return <section className="overview-detail card" aria-label={t('monitor.progress')}>
    <div>
      <h2 className="h2">{task.name}</h2>
      {task.canInterrupt != null && <p className="small mute">
        {task.verdict ? t(`panel.task.${task.verdict}`) : t('monitor.provisional')}
      </p>}
      <div role="status" aria-atomic="true" className="point-detail">
        <p><time className="mono mute">{point.time}</time> {point.title || t('monitor.snapshot')}</p>
        <p className="small mute">{t('monitor.passed', { passed: point.passed, total })}
          {lost > 0 && <span className="c-bad">{t('monitor.lost', { count: lost })}</span>}
        </p>
      </div>
      <TaskLinks task={task}/>
    </div>
    <div className="overview-plot">
      <div className="small mute"><span>{t('monitor.plotHint')}</span><span className="c-ok">{t('monitor.goal', { total })}</span></div>
      <div className="overview-graph" role="group" aria-label={t('monitor.timeline', { task: task.name })}
        onKeyDown={event => {
          const next = {
            ArrowRight: index + 1, ArrowLeft: index - 1, Home: 0, End: points.length - 1,
          }[event.key];
          if (next === undefined) return;
          event.preventDefault();
          event.currentTarget.querySelectorAll('button')[next]?.focus();
        }}>
        <svg aria-hidden="true" viewBox="0 0 100 100" preserveAspectRatio="none">
          {Array.from({ length: total + 1 }, (_, i) =>
            <path key={i} d={'M0 ' + height(i, total) + 'H100'} className={i === total ? 'overview-goal' : 'overview-grid'}/>)}
          <path className="overview-area" d={stepPath(coords) + 'V100H0Z'}/>
          <path d={stepPath(coords)} className="overview-line"/>
          <path d={'M' + coords[index]!.x + ' 0V100'} className="overview-cursor"/>
        </svg>
        {points.map((p, i) => {
          const decrease = regression(points, i);
          const progress = t('monitor.passed', { passed: p.passed, total })
            + (decrease ? t('monitor.lost', { count: decrease }) : '');
          const label = t('monitor.point', { task: task.name, time: p.time, title: p.title || t('monitor.snapshot'), progress });
          return <button key={i} className="timeline-point" aria-label={label} title={label}
            aria-pressed={index === i} onClick={() => choose(i)} onFocus={() => choose(i)}
            style={{ left: coords[i]!.x + '%', top: coords[i]!.y + '%' }}>
            <Mark kind={p.kind}/>
          </button>;
        })}
      </div>
      <div className="mono mute"><time>{first.time}</time><time>{last.time}</time></div>
    </div>
  </section>;
}

function TaskLinks({ task }: { task: MonitorTask }) {
  const t = useT();
  const comparison = task.route === '/monitor/compare';
  return <div className="task-links">
    {task.canInterrupt != null && <a className="btn s" href={href('/monitor/delivery', { project: task.id })}>{t('nav.delivery')}</a>}
    {!!task.readers?.length && <a className="btn s" href={href('/monitor/subtasks', { project: task.id })}>{t('monitor.openReaders')}</a>}
    <a className="btn s" href={href(task.route)}><Icon name={comparison ? 'fork' : 'back'} size={15}/>
      {t(comparison ? 'monitor.viewCompare' : 'monitor.back')}
    </a>
  </div>;
}

function TaskList({ overview, tasks }: { overview: Summary; tasks: MonitorTask[] }) {
  const t = useT();
  const backend = useBackend();
  const [chosen, choose] = useState<string>();
  const [notice, report] = useState<{ kind: 'stopped'; task: string } | Refused
    | { kind: 'stale' | 'failed' }>();
  const [busy, setBusy] = useState(false);
  const [stopping, setStopping] = useState<string>();
  const target = tasks.find(task => task.id === stopping && task.status === 'now' && (!overview.recorded || task.canInterrupt));
  const graph = useRef<HTMLDivElement>(null);
  const current = tasks.find(t => t.id === chosen)
    ?? tasks.find(t => t.points.some((_, i) => regression(t.points, i)))
    ?? tasks[0];
  async function stop(task: MonitorTask) {
    setStopping(undefined);
    setBusy(true);
    try {
      const result = await backend.act({ type: 'interrupt', id: task.id });
      report(result.kind === 'done' ? { kind: 'stopped', task: task.name } : result);
    } catch {
      report({ kind: 'failed' });
    } finally {
      setBusy(false);
    }
  }
  if (!current) return <div className="overview-empty">
    <Icon name="pulse" size={32}/><p>{t(overview.tasks.length ? 'monitor.noResults' : 'monitor.noTasks')}</p>
  </div>;
  return <>
    <div className="overview-list">
      <div className="overview-head small mute" aria-hidden="true">
        <span>{t('monitor.task')}</span>
        <span>{t('monitor.executor')}</span><span>{t('monitor.progress')}</span>
        <span>{t('monitor.usage')}</span><span>{t('nav.status')}</span><span>{t('monitor.action')}</span>
      </div>
      {tasks.map(task => {
        const { status } = task;
        const end = task.points.at(-1);
        return <div key={task.id} className="overview-row" data-current={task === current} data-status={status}>
          <button className="monitor-task" aria-pressed={task === current} onClick={event => {
            choose(task.id);
            if (!event.detail) requestAnimationFrame(() => graph.current?.querySelector('button')?.focus());
          }}>
            <span className="overview-name">
              <Icon name={task.route === '/monitor/compare' ? 'fork' : status === 'term' ? 'terminal' : 'develop'} size={19}/>
              <span className="sr">{t(labels[status])}</span>
              <span className="grow"><b title={task.caption || task.name}>{task.caption || task.name}</b>
                <span className="small mute clip" title={task.project}>{task.project}</span></span>
            </span>
            <span className="overview-who">{task.who}</span>
            <span className="overview-progress">
              {!!task.points.length && <Sparkline task={task}/>}
              <span className="clip" title={task.doing}>{task.doing}</span>
              <span className="sr">{t('monitor.passedSoFar', { passed: end?.passed ?? 0, total: task.total })}</span>
            </span>
            <span className="overview-used">{task.used}</span>
            <span aria-hidden="true"><TaskPill status={status}/></span>
          </button>
          {status === 'now' && (!overview.recorded || task.canInterrupt) ? <Button size="s" disabled={busy} onClick={() => setStopping(task.id)}>{t('monitor.stop')}</Button>
            : <a className="overview-open" href={href(task.route)}>
              {t(task.route === '/monitor/compare' ? 'monitor.choose' : status === 'term' && !overview.recorded ? 'monitor.takeOver' : 'monitor.view')}
              <Icon name="right" size={15}/>
            </a>}
        </div>;
      })}
      {notice && <p role="status" className="small mute">
        {notice.kind === 'stopped' ? t('monitor.stopped', { task: notice.task }) : notice.kind === 'refused' ? refusalText(t, notice.reason) :
          t(notice.kind === 'stale' ? 'monitor.changed' : 'monitor.stopFailed')}
      </p>}
    </div>
    {target && <StopTurn task={target.caption || target.name} cancel={() => setStopping(undefined)} confirm={() => stop(target)}/>}
    <div ref={graph}><Timeline key={current.id} task={current}/></div>
  </>;
}


function Metrics({ data, value, choose }: { data: Summary; value: string; choose: (state: string) => void }) {
  const t = useT();
  const history = data.recorded;
  const metrics = [
    ['ask', 'ask', 'common.statusAsk', data.waiting],
    ['active', 'now', 'monitor.readerRunning', data.running],
    ['done', 'ok', history ? 'monitor.completed' : 'monitor.doneToday', history?.completed ?? data.doneToday],
    ['bad', history ? 'bad' : 'idle', history ? 'monitor.failed' : 'monitor.blockedToday', history?.failed ?? data.blockedToday],
  ] as const;
  return <section className="monitor-metrics" aria-label={t(history ? 'monitor.recorded' : 'monitor.activeList')}>
    <div className="metric-counts">{metrics.map(([key, mark, label, count]) => {
      const content = <><span><Mark kind={mark} size={17}/>{t(label)}</span>{' '}<b>{String(count).padStart(2, '0')}</b></>;
      if (!history && (key === 'done' || key === 'bad')) return <div key={key}>{content}</div>;
      return <button key={key} aria-pressed={value === key} disabled={!count}
        onClick={() => choose(value === key ? 'all' : key)}>{content}</button>;
    })}</div>
    {data.tokens.length > 0 && <div className="metric-usage">
      <h2>{t(history ? 'monitor.received' : 'monitor.tokens')}</h2>
      {data.tokens.map(({ who, text, share }) =>
        <div key={who}><span className="clip" title={who}>{who}</span>
          <span className="token-bar">{share != null && <span style={{ width: share + '%' }}/>}</span>
          <span>{text}</span>
        </div>)}
    </div>}
  </section>;
}

export function Overview({ revision }: { revision?: string } = {}) {
  const t = useT();
  const [filter, setFilter] = useState('all');
  const { snapshot, error } = useView('overview', {}, revision);
  if (!snapshot) return <main className="state-page" role="status">{error ?? t('common.loading')}</main>;
  const data = snapshot.data;
  const states = [...new Set(data.tasks.map(task => task.status))];
  const options = [
    { key: 'all', name: t('monitor.allTasks') },
    ...(data.running ? [{ key: 'active', name: t('monitor.readerRunning') }] : []),
    ...states.map(key => ({ key, name: t(labels[key]) })),
  ];
  const selected = options.find(option => option.key === filter) ?? options[0]!;
  const tasks = data.tasks.filter(({ status }) => selected.key === 'all' || selected.key === status ||
    (selected.key === 'active' && (status === 'now' || (data.recorded && status === 'term'))));
  return <main className="page overview">
    <Metrics data={data} value={selected.key} choose={setFilter}/>
    <header className="overview-title">
      <div>
        <h2>{t('monitor.activeList')}</h2>
        <h1>{t('monitor.overview', { waiting: data.waiting, running: data.running })}</h1>
      </div>
      {states.length > 1 && <ChoiceMenu label={t('nav.status') + ' · ' + selected.name} className="btn" align="right" placement="down"
        value={selected.key} onChange={setFilter} options={options}/>}
    </header>
    {!!data.recorded?.unavailable && <p className="mute">{t('monitor.totals', data.recorded)}</p>}
    <TaskList overview={data} tasks={tasks}/>
    {data.events.length > 0 && <div className="overview-today">
      <section><h2 className="h2"><Icon name="clock" size={19}/>{t(data.recorded ? 'monitor.recent' : 'monitor.events')}</h2>
        {data.events.map(({ mark, time, text }, i) =>
          <p key={i}><time className="mute mono">{time}</time>
            {mark === 'shield' ? <span className="c-ok"><Icon name="shieldok" size={16}/></span> : <Mark kind={mark} label/>}
            {text}
          </p>)}
      </section>
    </div>}
  </main>;
}
