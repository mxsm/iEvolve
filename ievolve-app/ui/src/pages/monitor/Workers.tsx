import { useEffect, useReducer, useState } from 'react';
import { href } from '../../app/routes';
import type { Action } from '../../backend/contract';
import { useBackend, useView } from '../../backend/context';
import { ApprovalCard } from '../../components/ApprovalCard';
import { Button, CheckBars } from '../../components/ui';
import type { ComparisonRun, ComparisonView, ExecutorId, Project } from '../../domain/generated';
import { refusalText, useT } from '../../i18n';
import './compare.css';

const names = { native: 'iEvolve', pi: 'Pi', codex: 'Codex', dsh: 'DSH', all: '—' };

function toggle<T>(list: T[], value: T) {
  return list.includes(value) ? list.filter(v => v !== value) : [...list, value];
}

type Submit = (action: Action) => Promise<void>;
type Controls = { project: string; busy: boolean; submit: Submit };

function Setup({ view, project, busy, submit }: Controls & { view: ComparisonView }) {
  const t = useT();
  const [text, edit] = useState('');
  const [executors, choose] = useState<ExecutorId[]>([]);
  const [omit, exclude] = useState<string[]>([]);
  const enough = view.executors.filter(e => !e.reason).length >= 2;
  const hasChecks = view.criteria.some(c => !c.choice || !omit.includes(c.choice));
  return <section className="comparison-setup card">
    <label>{t('monitor.goalText')}
      <textarea rows={3} value={text} onChange={e => edit(e.target.value)} disabled={busy}/>
    </label>
    <fieldset disabled={busy}>
      <legend className="h2">{t('monitor.chooseWorkers')}</legend>
      {view.executors.map(({ id, reason }) => <label key={id}>
        <input type="checkbox" disabled={!!reason} checked={executors.includes(id)} onChange={() => choose(toggle(executors, id))}/>
        {names[id]} {reason && <span className="small mute">{refusalText(t, { code: reason, details: {} })}</span>}
      </label>)}
      {!enough && <p className="small mute">{t('monitor.notReady')}</p>}
    </fieldset>
    <fieldset disabled={busy}>
      <legend className="h2">{t('panel.criteria')}</legend>
      {view.criteria.map(({ name, how, from, choice }) => <label key={name}>
        <input type="checkbox" disabled={!choice} checked={!choice || !omit.includes(choice)}
          onChange={() => choice && exclude(toggle(omit, choice))}/>
        {name} <code>{how}</code> <span className="small mute">{from}</span>
      </label>)}
      {!view.criteria.length && <p className="small mute">{t('monitor.requireChecks')}</p>}
    </fieldset>
    <p>{t('monitor.resources')}</p>
    <div className="actions">
      <Button variant="primary" disabled={busy || !enough || !text.trim() || executors.length < 2 || !hasChecks}
        onClick={() => void submit({ type: 'compare', project, executors, text, selection: { revision: view.revision, omit } })}>
        {t('monitor.reviewRun')}
      </Button>
    </div>
  </section>;
}

function Results({ run, project, busy, submit, refresh }: Controls & { run: ComparisonRun; refresh: () => void }) {
  const t = useT();
  const total = run.criteria.length;
  const running = run.phase === 'running';
  return <>
    <section className="common-results">
      <h2 className="h2">{run.goal}</h2>
      <p>{run.executors.map(id => names[id]).join(' · ')}</p>
      {run.criteria.map(c => <p key={c.name}>{c.name} · <code>{c.how}</code></p>)}
      <div className="actions">
        <p role="status" className="grow">{run.phase === 'insufficient' ? t('panel.noEvidence') :
          t(`monitor.phases.${run.phase}`)} {run.selected && names[run.selected]}</p>
        {run.phase !== 'applying' && <Button size="s" disabled={busy} onClick={() => void submit({
          type: 'endComparison', project, run: run.id,
        })}>{t(running ? 'monitor.stop' : 'monitor.clearRun')}</Button>}
      </div>
    </section>
    {run.prompt && <ApprovalCard key={run.prompt.id} request={run.prompt} onAnswered={refresh}/>}
    {run.results.length > 0 && <section className="candidates" aria-label={t('monitor.differences')}>
      {run.results.map(result => <article className="card candidate" key={result.who}
        data-chosen={run.selected === result.who} aria-label={names[result.who]}>
        <div className="actions">
          <h2 className="h2 grow">{names[result.who]}</h2>
          <CheckBars passed={result.passed} total={total} running={0}/>
          <span>{t('monitor.score', { passed: result.passed, total })}</span>
        </div>
        <p>{t(`panel.task.${result.verdict}`)}</p>
        <p className="small mute">{t('monitor.requests', { count: result.requests, tokens: result.tokens ?? '—' })}</p>
        <a className="btn s" href={href('/monitor/delivery', { project: result.session })}>{t('monitor.evidence')}</a>
        {!result.changes.length && <p>{t('monitor.unchanged')}</p>}
        {result.changes.map(change => <div key={change.path}>
          <h3>{change.path}</h3>
          {change.before != null && <><span className="label">{t('monitor.before')}</span><pre>{change.before}</pre></>}
          <span className="label">{t('monitor.after')}</span><pre>{change.after}</pre>
        </div>)}
        {result.eligible && run.phase === 'ready' && <Button disabled={busy} onClick={() => void submit({
          type: 'selectResult', project, run: run.id, who: result.who,
        })}>{t('monitor.select', { who: names[result.who] })}</Button>}
      </article>)}
    </section>}
  </>;
}

function Board({ project }: { project: string }) {
  const t = useT();
  const backend = useBackend();
  const [tick, refresh] = useReducer(n => n + 1, 0);
  const { snapshot, error } = useView('comparison', { project }, String(tick));
  const [busy, setBusy] = useState(false);
  const [message, report] = useState('');
  const phase = snapshot?.data.run?.phase;
  useEffect(() => {
    if (phase !== 'running' && phase !== 'applying') return;
    const timer = setTimeout(refresh, 450);
    return () => clearTimeout(timer);
  }, [snapshot, phase]);
  const submit = async (action: Action) => {
    setBusy(true);
    report('');
    try {
      const response = await backend.act(action);
      if (response.kind !== 'done') report(response.kind === 'stale' ? t('monitor.resultsChanged') : refusalText(t, response.reason));
    } catch { report(t('common.failed')); }
    finally { setBusy(false); refresh(); }
  };
  if (!snapshot) return <p role="status">{error || t('common.loading')}</p>;
  const view = snapshot.data;
  return <>
    {message && <p role="alert" className="c-bad">{message}</p>}
    {view.run ? <Results project={project} run={view.run} submit={submit} refresh={refresh} busy={busy}/> :
      <Setup key={view.revision} project={project} view={view} submit={submit} busy={busy}/>}
  </>;
}

export function Workers({ projects }: { projects: Project[] }) {
  const t = useT();
  const [chosen, select] = useState('');
  const project = projects.find(p => p.id === chosen)?.id ?? projects[0]?.id;
  return <main className="page scroll comparison">
    <header className="page-head">
      <h1>{t('nav.compare')}</h1>
      {project && <select aria-label={t('nav.project')} value={project} onChange={e => select(e.target.value)}>
        {projects.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
      </select>}
    </header>
    {project ? <Board key={project} project={project}/> : <p>{t('nav.noProjects')}</p>}
  </main>;
}
