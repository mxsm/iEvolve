import { useEffect, useReducer, useState } from 'react';
import { href } from '../../app/routes';
import type { Action } from '../../backend/contract';
import { useBackend, useView } from '../../backend/context';
import { Button, Icon, Mark } from '../../components/ui';
import type { ComparisonView, ExecutorId, Project } from '../../domain/generated';
import { refusalText, useT } from '../../i18n';
import { Results, type Controls, names } from './RunReview';
import './compare.css';
import './workers.css';

function toggle<T>(list: T[], value: T) {
  return list.includes(value) ? list.filter(v => v !== value) : [...list, value];
}

function Setup({ view, project, busy, submit }: Controls & { view: ComparisonView }) {
  const t = useT();
  const [text, edit] = useState('');
  const [executors, choose] = useState<ExecutorId[]>([]);
  const [omit, exclude] = useState<string[]>([]);
  const enough = view.executors.filter(e => !e.reason).length >= 2;
  const checks = view.criteria.filter(c => !c.choice || !omit.includes(c.choice));
  const settings = href('/manage/executors', { project });
  return <section className="comparison-setup">
    <div className="comparison-goal">
      <textarea aria-label={t('monitor.goalText')} placeholder={t('monitor.goalText')} rows={3}
        value={text} onChange={event => edit(event.target.value)} disabled={busy}/>
      <fieldset disabled={busy} className="worker-checks">
        <legend><Icon name="shield" size={16}/>{t('monitor.criteriaCount', { count: checks.length })}</legend>
        {view.criteria.map(({ name, how, from, choice }, index) => <label key={index}>
          <input type="checkbox" disabled={!choice} checked={!choice || !omit.includes(choice)}
            onChange={() => choice && exclude(toggle(omit, choice))}/>
          <span>{name} <code>{how}</code> <span className="small mute">{from}</span></span>
        </label>)}
        {!view.criteria.length && <p className="small mute">{t('monitor.requireChecks')}</p>}
      </fieldset>
    </div>
    <fieldset disabled={busy} className="worker-options">
      <legend className="sr">{t('monitor.chooseWorkers')}</legend>
      {view.executors.map(({ id, reason }) => <label key={id}>
        <span className="worker-identity">
          <Icon name={id === 'codex' ? 'codex' : id === 'pi' ? 'cpu' : 'terminal'} size={23}/>
          {names[id]}
          <input type="checkbox" disabled={!!reason} checked={executors.includes(id)} onChange={() => choose(toggle(executors, id))}/>
        </span>
        <span>{t(id === 'codex' ? 'monitor.paidWorker' : 'monitor.localWorker')}</span>
        <span className="worker-availability small"><Mark kind={reason ? 'idle' : 'ok'} size={16}/>
          {reason ? refusalText(t, { code: reason, details: {} }) : t('monitor.available')}
        </span>
      </label>)}
    </fieldset>
    <div className="worker-note">
      <p><Icon name="clock" size={17}/>{t('monitor.selectedCount', { count: executors.length })} · {t('monitor.approvalNeeded')}</p>
      {!enough && <p className="c-bad">{t('monitor.notReady')}</p>}
      <p className="small mute">{t('monitor.resources')}</p>
    </div>
    <div className="section-actions">
      <a className="section-link" href={settings}>{t('monitor.manageWorkers')}<Icon name="right" size={16}/></a>
      <Button variant="primary" disabled={busy || !enough || !text.trim() || executors.length < 2 || checks.length === 0}
        onClick={() => void submit({ type: 'compare', project, executors, text, selection: { revision: view.revision, omit } })}>
        {t('monitor.reviewRun')}
      </Button>
    </div>
  </section>;
}

function Steps({ current }: { current: number }) {
  const t = useT();
  return <ol className="worker-steps">
    {(['monitor.config', 'monitor.results', 'monitor.applyResult'] as const).map((step, index) =>
      <li key={step} aria-current={index === current ? 'step' : undefined}>
        {index > 0 && <Icon name="right" size={15}/>}
        {index < current ? <Mark kind="ok" size={16}/> : <b>{index + 1}</b>}
        {t(step)}
      </li>)}
  </ol>;
}

function Board({ project, projects }: { project: string; projects: Project[] }) {
  const t = useT();
  const backend = useBackend();
  const [tick, refresh] = useReducer(n => n + 1, 0);
  const { snapshot, error } = useView('comparison', { project }, String(tick));
  const [busy, setBusy] = useState(false);
  const [message, report] = useState('');
  const run = snapshot?.data.run;
  useEffect(() => {
    if (!busy && run?.phase !== 'running' && run?.phase !== 'applying') return;
    const timer = setTimeout(refresh, 450);
    return () => clearTimeout(timer);
  }, [snapshot, busy, run?.phase]);
  const submit = async (action: Action) => {
    if (busy) return;
    setBusy(true);
    report('');
    try {
      const response = await backend.act(action);
      if (response.kind !== 'done') report(response.kind === 'stale' ? t('monitor.resultsChanged') : refusalText(t, response.reason));
    } catch { report(t('common.failed')); }
    finally { setBusy(false); refresh(); }
  };
  if (!snapshot) return <div className="state-page" role="status">
    {error || t('common.loading')}
    {error && <Button onClick={refresh}>{t('monitor.retryLoad')}</Button>}
  </div>;
  const applied = run?.phase === 'applied' && run.selected;
  return <>
    <header className="worker-heading">
      <div>
        <h1>{applied ? t('monitor.resultApplied', { who: names[applied] }) : t(run ? 'monitor.resultReady' : 'monitor.goalText')}</h1>
        <select aria-label={t('nav.project')} value={project} disabled={busy}
          onChange={e => { location.hash = href('/monitor/compare', { project: e.target.value }); }}>
          {projects.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
        </select>
      </div>
      <Steps current={!run ? 0 : ['applying', 'applied', 'conflict'].includes(run.phase) ? 2 : 1}/>
    </header>
    {message && <p role="alert" className="c-bad">{message}</p>}
    {run ? <Results key={run.id} project={project} run={run} submit={submit} refresh={refresh} busy={busy}/> :
      <Setup key={snapshot.data.revision} project={project} view={snapshot.data} submit={submit} busy={busy}/>}
  </>;
}

export function Workers({ projects, initial }: { projects: Project[]; initial?: string }) {
  const t = useT();
  const project = projects.find(p => p.id === initial)?.id ?? projects[0]?.id;
  return <main className="page comparison workers">
    {project ? <Board key={project} project={project} projects={projects}/> : <p className="state-page" role="status">
      <Icon name="folder" size={32}/>{t('nav.noProjects')}
    </p>}
  </main>;
}
