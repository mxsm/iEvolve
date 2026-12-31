import { useEffect, useRef, useState } from 'react';
import { href } from '../../app/routes';
import type { Action } from '../../backend/contract';
import { ApprovalCard } from '../../components/ApprovalCard';
import { Button, Icon, Mark } from '../../components/ui';
import type { ComparisonRun, ComparisonResult, ExecutorId } from '../../domain/generated';
import { useT } from '../../i18n';
import { StopTurn } from '../session/StopTurn';

export const names = { native: 'iEvolve', pi: 'Pi', codex: 'Codex', dsh: 'DSH', all: '—' };
export type Controls = { project: string; busy: boolean; submit: (action: Action) => Promise<void> };

function Candidate({ result, total, selected, busy, choose }: {
  result: ComparisonResult; total: number; selected: boolean; busy: boolean; choose?: () => void;
}) {
  const t = useT();
  const { who, verdict, passed } = result;
  const state = verdict === 'passed' ? 'done' : verdict === 'failed' ? 'bad' : 'idle';
  return <article className="card candidate" data-chosen={selected} data-verdict={state} aria-label={names[who]}>
    <header className="candidate-head">
      <h2>{names[who]}</h2>
      <span className="task-pill" data-state={state}><Mark kind={state === 'done' ? 'ok' : state} size={16}/>
        {t(`panel.task.${verdict}`)}
      </span>
    </header>
    <div className="candidate-score">
      <b>{passed} / {total}</b><span className="sr">{t('monitor.score', { passed, total })}</span>
      <span className="small mute">{t('monitor.requests', { count: result.requests, tokens: result.tokens ?? '—' })}</span>
    </div>
    <div className="candidate-meter"><span style={{ width: 100 * passed / Math.max(1, total) + '%' }}/></div>
    <a className="monitor-link" href={href('/monitor/delivery', { project: result.session })}>
      {t('monitor.evidence')}<Icon name="right" size={15}/>
    </a>
    {!result.changes.length && <p className="mute">{t('monitor.unchanged')}</p>}
    {result.changes.map(change => <div className="candidate-change" key={change.path}>
      <h3><Icon name="file" size={17}/>{change.path}</h3>
      {change.before != null && <>
        <span className="label">{t('monitor.before')}</span>
        <pre className="scroll" tabIndex={0} role="region" aria-label={t('monitor.before') + ' · ' + change.path}>{change.before}</pre>
      </>}
      <span className="label">{t('monitor.after')}</span>
      <pre className="scroll" tabIndex={0} role="region" aria-label={t('monitor.after') + ' · ' + change.path}>{change.after}</pre>
    </div>)}
    {choose && <Button disabled={busy} aria-pressed={selected} onClick={choose}>
      {selected && <Icon name="check" size={16}/>}{t(selected ? 'monitor.selected' : 'monitor.select', { who: names[who] })}
    </Button>}
  </article>;
}

export function Results({ run, project, busy, submit, refresh }: Controls & { run: ComparisonRun; refresh: () => void }) {
  const t = useT();
  const [choice, choose] = useState<ExecutorId>();
  const [stopping, stop] = useState(false);
  const confirm = useRef<HTMLDivElement>(null);
  const approval = useRef<HTMLDivElement>(null);
  const { phase, selected } = run;
  const ready = phase === 'ready' && !run.prompt;
  const running = phase === 'running';
  const winner = phase === 'applied' && run.results.find(r => r.who === selected);
  const proposed = ready && run.results.find(r => r.who === choice && r.eligible && r.verdict === 'passed');
  const highlighted = winner || proposed || undefined;
  const end = () => void submit({ type: 'endComparison', project, run: run.id });
  useEffect(() => {
    if (run.prompt) approval.current?.scrollIntoView?.({ block: 'start' });
  }, [run.prompt?.id]);
  useEffect(() => {
    if (choice) confirm.current?.scrollIntoView?.({ block: 'nearest' });
  }, [choice]);
  return <>
    <section className="comparison-run">
      <div>
        <h2 className="h2">{run.goal}</h2>
        {run.criteria.map((c, i) => <p key={i} className="small mute">{c.name} · <code>{c.how}</code></p>)}
      </div>
      {phase !== 'applying' && <Button size="s" disabled={busy} onClick={() => running ? stop(true) : end()}>
        {t(running ? 'monitor.stop' : 'monitor.clearRun')}
      </Button>}
    </section>
    {stopping && running && <StopTurn task={run.goal} cancel={() => stop(false)} confirm={() => { stop(false); end(); }}/>}
    {run.prompt && <div ref={approval}><ApprovalCard key={run.prompt.id} request={run.prompt} onAnswered={refresh}/></div>}
    <section className="candidates run-candidates" aria-label={t('monitor.differences')}>
      {run.results.map(result => <Candidate key={result.who} result={result} total={run.criteria.length}
        busy={busy} selected={highlighted?.who === result.who}
        choose={ready && result.eligible && result.verdict === 'passed'
          ? () => choose(choice === result.who ? undefined : result.who) : undefined}/>)}
      {running && run.executors.filter(id => !run.results.some(result => result.who === id)).map(id =>
        <article key={id} className="card candidate pending-worker"><h2>{names[id]}</h2>
          <p><Mark kind="now"/>{t('monitor.workerPending')}</p>
        </article>)}
    </section>
    <div className="worker-decision monitor-actions" ref={confirm} data-phase={phase}>
      <div role="status">
        <p><Mark size={19} kind={running || phase === 'applying' ? 'now' : ready ? 'ask' :
          phase === 'applied' ? 'ok' : phase === 'conflict' ? 'bad' : 'idle'}/>
          {proposed ? t('monitor.selection', { who: names[proposed.who] }) :
            phase === 'insufficient' ? t('panel.noEvidence') : t(`monitor.phases.${phase}`)}
          {winner && ' ' + names[winner.who]}
        </p>
        {proposed && <p className="small mute">{t('monitor.visibleFiles', { value: proposed.changes.length })} · {t('monitor.pendingSelection')} {t('monitor.applyCaution')}</p>}
      </div>
      {proposed && <div className="decision-buttons">
        <Button disabled={busy} onClick={() => choose(undefined)}>{t('panel.cancel')}</Button>
        <Button variant="primary" disabled={busy} onClick={() => {
          choose(undefined);
          void submit({ type: 'selectResult', project, run: run.id, who: proposed.who });
        }}>{t('monitor.confirmApply', { who: names[proposed.who] })}</Button>
      </div>}
      {!running && phase !== 'applying' && !ready && <div className="decision-buttons">
        <Button disabled={busy} title={t('monitor.resetComparison')} onClick={end}>{t('monitor.compareAgain')}</Button>
        {winner && <a className="btn primary" href={href('/monitor/delivery', { project: winner.session })}>{t('monitor.openEvidence')}</a>}
      </div>}
    </div>
  </>;
}
