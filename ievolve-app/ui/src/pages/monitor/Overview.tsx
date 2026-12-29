import { useRef, useState } from 'react';
import { href } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { Button, ChoiceMenu, Icon, Mark } from '../../components/ui';
import type { MonitorTask, Overview as Summary, TrailPoint } from '../../domain/monitor';
import { refusalText, useT } from '../../i18n';
import './overview.css';

const labels = {
  idle: 'common.statusStopped',
  now: 'common.statusNow', ask: 'common.statusAsk', bad: 'nav.bad', term: 'monitor.fromTerminal', done: 'nav.completed',
} as const;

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
  if (!first || !last) return <p className="mute">{t('monitor.noRecords')}</p>;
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
  const comparison = task.route === '/monitor/compare';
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
      <a className="btn s" href={href(task.route)}><Icon name={comparison ? 'fork' : 'back'} size={15}/>
        {t(comparison ? 'monitor.viewCompare' : 'monitor.back')}
      </a>
      {task.canInterrupt != null && <a className="btn s" href={href('/monitor/delivery', { project: task.id })}>{t('nav.delivery')}</a>}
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

function TaskList({ overview, tasks }: { overview: Summary; tasks: MonitorTask[] }) {
  const t = useT();
  const backend = useBackend();
  const [chosen, choose] = useState<string>();
  const [notice, report] = useState<{ kind: 'stopped'; task: string } | Refused
    | { kind: 'stale' | 'failed' }>();
  const [busy, setBusy] = useState(false);
  const graph = useRef<HTMLDivElement>(null);
  const current = tasks.find(t => t.id === chosen)
    ?? tasks.find(t => t.points.some((_, i) => regression(t.points, i)))
    ?? tasks[0];
  async function stop(task: MonitorTask) {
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
    <Icon name="pulse" size={32}/><p>{t('monitor.noTasks')}</p>
  </div>;
  return <>
    <div className="overview-list">
      <div className="overview-head small mute" aria-hidden="true">
        <span>{t('monitor.task')}</span>
        <span className="overview-axis">{overview.ticks.map(tick =>
          <span key={tick.x} title={tick.label} style={{ left: tick.x * 2 + '%' }}>{overview.recorded ? tick.label.slice(11, 19) :
            tick.x === 50 ? t('monitor.now') : tick.label}</span>)}</span>
        <span>{t('monitor.activity')}</span><span>{t('monitor.usage')}</span>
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
              {status === 'term' ? <span className="c-term"><Icon name="term" size={16}/></span>
                : <Mark kind={status === 'done' ? 'ok' : status}/>}
              <span className="sr">{t(labels[status])}</span>
              <span className="grow"><b title={task.name}>{task.name}</b><span className="small mute">{task.who}</span></span>
            </span>
            <Sparkline task={task}/>
            <span className="overview-progress">{overview.recorded ? <>{t(labels[status])} · {task.doing}</> : task.doing}
              <span className="sr">{t('monitor.passedSoFar', { passed: end?.passed ?? 0, total: task.total })}</span>
            </span>
            <span className="overview-used">{task.used}</span>
          </button>
          {status === 'now' && (!overview.recorded || task.canInterrupt) ? <Button size="s" disabled={busy} onClick={() => stop(task)}>{t('monitor.stop')}</Button>
            : <a className={status === 'ask' ? 'btn primary s' : 'btn s'} href={href(task.route)}>
              {t(task.route === '/monitor/compare' ? 'monitor.choose' : status === 'term' && !overview.recorded ? 'monitor.takeOver' : 'monitor.view')}
            </a>}
        </div>;
      })}
      {notice && <p role="status" className="small mute">
        {notice.kind === 'stopped' ? t('monitor.stopped', { task: notice.task }) : notice.kind === 'refused' ? refusalText(t, notice.reason) :
          t(notice.kind === 'stale' ? 'monitor.changed' : 'monitor.stopFailed')}
      </p>}
    </div>
    <div ref={graph}><Timeline key={current.id} task={current}/></div>
  </>;
}

export function Overview({ revision }: { revision?: string } = {}) {
  const t = useT();
  const [filter, setFilter] = useState('all');
  const { snapshot, error } = useView('overview', {}, revision);
  if (!snapshot) return <main className="state-page" role="status">{error ?? t('common.loading')}</main>;
  const data = snapshot.data;
  const states = [...new Set(data.tasks.map(task => task.status))];
  const value = states.find(state => state === filter) ?? 'all';
  const tasks = value === 'all' ? data.tasks : data.tasks.filter(task => task.status === value);
  return <main className="page scroll overview">
    <header className="page-head">
      <div>
        <h1>{t('monitor.overview', { waiting: data.waiting, running: data.running })}</h1>
        <p>{data.recorded ? t('monitor.totals', data.recorded) : t('monitor.today', { done: data.doneToday, blocked: data.blockedToday })}</p>
      </div>
      {states.length > 1 && <ChoiceMenu label={t('nav.status') + ' · ' + t(value === 'all' ? 'monitor.allTasks' : labels[value])} className="btn" align="right" placement="down"
        value={value} onChange={setFilter} options={[
          { key: 'all', name: t('monitor.allTasks') },
          ...states.map(key => ({ key, name: t(labels[key]) })),
        ]}/>}
    </header>
    <TaskList overview={data} tasks={tasks}/>
    {(data.events.length > 0 || data.tokens.length > 0) && <div className="overview-today">
      {data.events.length > 0 && <section><h2 className="h2"><Icon name="clock" size={19}/>{t(data.recorded ? 'monitor.recent' : 'monitor.events')}</h2>
        {data.events.map(({ mark, time, text }, i) =>
          <p key={i}><time className="mute mono">{time}</time>
            {mark === 'shield' ? <span className="c-ok"><Icon name="shieldok" size={16}/></span> : <Mark kind={mark} label/>}
            {text}
          </p>)}
      </section>}
      {data.tokens.length > 0 && <section><h2 className="h2"><Icon name="cpu" size={19}/>{t(data.recorded ? 'monitor.received' : 'monitor.tokens')}</h2>
        {data.tokens.map(({ who, text, share }) =>
          <p key={who}><span className="token-source">{who}</span>
            {share != null && <span className="token-bar grow"><span style={{ width: share + '%' }}/></span>}
            <span className={share == null ? 'mute' : ''}>{text}</span>
          </p>)}
      </section>}
    </div>}
  </main>;
}
