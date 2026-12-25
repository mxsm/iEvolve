import { useRef, useState } from 'react';
import { href } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import { Button, Icon, Mark } from '../../components/ui';
import type { MonitorTask, Overview as Summary, TrailPoint } from '../../domain/monitor';
import './overview.css';

const labels = { now: '正在做', ask: '等你决定', bad: '已中断', term: '来自终端', done: '已完成' };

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
      <path d={stepPath(points)} className="overview-line"/>
    </svg>
    {end && <span className="overview-end" style={{ left: end.x + '%', top: end.y + '%' }}/>}
  </span>;
}

function Timeline({ task }: { task: MonitorTask }) {
  const { points, total } = task;
  const [chosen, choose] = useState<number>();
  const first = points[0];
  const last = points.at(-1);
  if (!first || !last) return <p className="mute">还没有验收记录</p>;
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
  return <section className="overview-detail card" aria-label="验收进度">
    <div>
      <h2 className="h2">{task.name}</h2>
      <div role="status" aria-atomic="true" className="point-detail">
        <p><time className="mono mute">{point.time}</time> {point.title}</p>
        <p className="small mute">通过 {point.passed} / {total} 项
          {lost > 0 && <span className="c-bad">，回退 {lost} 项</span>}
        </p>
      </div>
      <a className="btn s" href={href(task.route)}><Icon name={comparison ? 'fork' : 'back'} size={15}/>{comparison ? '查看对比' : '回到会话'}</a>
    </div>
    <div className="overview-plot">
      <div className="small mute"><span>越高，通过的标准越多</span><span className="c-ok">全部通过 · {total} 项</span></div>
      <div className="overview-graph" role="group" aria-label={task.name + '的验收时间线'}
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
          <path d={stepPath(coords)} className="overview-line"/>
          <path d={'M' + coords[index]!.x + ' 0V100'} className="overview-cursor"/>
        </svg>
        {points.map((p, i) => {
          const decrease = regression(points, i);
          const label = task.name + '，' + p.time + '，' + p.title + '，通过 ' + p.passed + ' / ' + total + ' 项'
            + (decrease ? '，回退 ' + decrease + ' 项' : '');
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

function TaskList({ overview }: { overview: Summary }) {
  const backend = useBackend();
  const [chosen, choose] = useState<string>();
  const [notice, report] = useState('');
  const [busy, setBusy] = useState(false);
  const graph = useRef<HTMLDivElement>(null);
  const { tasks } = overview;
  const current = tasks.find(t => t.id === chosen)
    ?? tasks.find(t => t.points.some((_, i) => regression(t.points, i)))
    ?? tasks[0];
  async function stop(task: MonitorTask) {
    setBusy(true);
    try {
      const result = await backend.act({ type: 'interrupt', id: task.id });
      report(result.kind === 'done' ? '已停下「' + task.name + '」' : result.kind === 'refused' ? result.reason : '任务状态已变化，请重试');
    } catch {
      report('未能停下任务，请重试');
    } finally {
      setBusy(false);
    }
  }
  if (!current) return <p className="mute">还没有进行中的任务</p>;
  return <>
    <div className="overview-list">
      <div className="overview-head small mute" aria-hidden="true">
        <span>任务</span>
        <span className="overview-axis">{overview.ticks.map(tick =>
          <span key={tick.x} style={{ left: tick.x * 2 + '%' }}>{tick.label}</span>)}</span>
        <span>现在在做什么</span><span>用了</span>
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
              <span className="sr">{labels[status]}</span>
              <span className="grow"><b>{task.name}</b><span className="small mute">{task.who}</span></span>
            </span>
            <Sparkline task={task}/>
            <span className="overview-progress">{task.doing}
              <span className="sr">已通过 {end?.passed ?? 0} / {task.total} 项</span>
            </span>
            <span className="mute">{task.used}</span>
          </button>
          {status === 'now' ? <Button size="s" disabled={busy} onClick={() => stop(task)}>停下</Button>
            : <a className={status === 'ask' ? 'btn primary s' : 'btn s'} href={href(task.route)}>
              {task.route === '/monitor/compare' ? '去挑' : status === 'term' ? '去接手' : '去看看'}
            </a>}
        </div>;
      })}
      {notice && <p role="status" className="small mute">{notice}</p>}
    </div>
    <div ref={graph}><Timeline key={current.id} task={current}/></div>
  </>;
}

export function Overview() {
  const { snapshot, error } = useView('overview', {});
  if (!snapshot) return <main className="state-page" role="status">{error ?? '正在加载…'}</main>;
  const data = snapshot.data;
  return <main className="page scroll overview">
    <header className="page-head">
      <h1>{data.waiting} 件等你决定，{data.running} 件在做</h1>
      <p>今天做完 {data.doneToday} 件，沙箱拦下 {data.blockedToday} 次</p>
    </header>
    <TaskList overview={data}/>
    <div className="overview-today">
      <section><h2 className="h2">今天的动静</h2>
        {data.events.map(({ mark, time, text }, i) =>
          <p key={i}><time className="mute mono">{time}</time>
            {mark === 'shield' ? <span className="c-ok"><Icon name="shieldok" size={16}/></span> : <Mark kind={mark} label/>}
            {text}
          </p>)}
      </section>
      <section><h2 className="h2">今天用了多少 token</h2>
        {data.tokens.map(({ who, text, share }) =>
          <p key={who}><span className="token-source">{who}</span>
            {share != null && <span className="token-bar grow"><span style={{ width: share + '%' }}/></span>}
            <span className={share == null ? 'mute' : ''}>{text}</span>
          </p>)}
      </section>
    </div>
  </main>;
}
