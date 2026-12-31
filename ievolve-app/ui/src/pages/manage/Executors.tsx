import { useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { Button, Icon, Mark } from '../../components/ui';
import type { Executor, ToolsAction } from '../../domain/tools';
import { refusalText, useT } from '../../i18n';
import './tools.css';

const levels = ['results', 'steps', 'asks', 'block'] as const;
const resources = ['time', 'rounds', 'tokens', 'cost'] as const;

function Boundaries({ executor }: { executor: Executor }) {
  const t = useT();
  return <>
    <section className="executor-map" aria-label={t('tools.executor.boundaries')}>
      <div><h3>{t('tools.executor.project')}</h3><p className="mute">{executor.work}</p></div>
      <Icon name="arrow"/>
      <div className="executor-environment">
        <h3><span className="c-ok"><Icon name="shieldok" size={15}/></span>{t('tools.executor.inside')}</h3>
        <ul className="actions">{executor.environment.map(item => <li className="chip" key={item}>{item}</li>)}</ul>
      </div>
      <Icon name="arrow"/>
      <div><h3>{t('tools.executor.outside')}</h3><p className="mute">{executor.permitted}</p></div>
    </section>
    <div className="executor-excluded mute small">
      <h3 className="c-bad">{t('tools.executor.excluded')}</h3>{executor.excluded.map(item => <span key={item}>{item}</span>)}
    </div>
    {executor.note && <p className="mute small">{executor.note}</p>}
    <section>
      <h3>{t('tools.executor.control')}</h3>
      <ol className="executor-levels small">
        {levels.map((title, i) => <li key={title} className={i < executor.level ? 'available' : 'mute'}>
          {t(`tools.executor.${title}`)}<span className="sr">{t(i < executor.level ? 'tools.executor.supported' : 'tools.executor.unsupported')}</span>
        </li>)}
      </ol>
    </section>
    <section>
      <h3>{t('tools.executor.budget')}</h3>
      <dl className="executor-budget small">
        {resources.map((key, i) => <div key={key}>
          <dt className="mute">{t(`tools.executor.${key}`)}</dt>
          <dd className={executor.budgets[i]?.unknown ? 'c-sun' : undefined}>{executor.budgets[i]?.text}</dd>
        </div>)}
      </dl>
    </section>
  </>;
}

export function Executors({ scene }: { scene?: string }) {
  const t = useT();
  const backend = useBackend();
  const { snapshot, error } = useView('tools', { scene });
  const [selected, select] = useState('Codex');
  const [adding, setAdding] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Refused | { kind: 'stale' | 'failed' }>();
  async function act(action: ToolsAction) {
    setBusy(true);
    setProblem(undefined);
    try {
      const result = await backend.act(action);
      if (result.kind !== 'done') setProblem(result);
      else if (action.op === 'addExecutor' && snapshot?.data.availableExecutor) {
        select(snapshot.data.availableExecutor.id);
        setAdding(false);
      }
    } catch {
      setProblem({ kind: 'failed' });
    } finally {
      setBusy(false);
    }
  }
  if (!snapshot) return <main className="state-page" role="status">{error || t('tools.executor.loading')}</main>;
  const { executors, availableExecutor } = snapshot.data;
  const current = executors.find(item => item.id === selected) ?? executors[0];
  if (!current) return <main className="state-page">
    <Icon name="agent" size={32}/><h1 className="h1">{t('tools.executor.empty')}</h1>
    <p>{t('tools.executor.emptyHint')}</p>
  </main>;
  const ready = executors.filter(item => !item.setup).length;
  return <main className="page scroll tools-page">
    <header className="page-head">
      <h1>{t('tools.executor.summary', { ready, remaining: executors.length - ready })}</h1>
      <p>{t('tools.executor.criteria')}</p>
    </header>
    <div className="executor-layout">
      <div aria-label={t('tools.executor.select')} role="group">
        {executors.map(item => <button key={item.id} className="executor-row" aria-pressed={!adding && item === current}
          onClick={() => { select(item.id); setAdding(false); setProblem(undefined); }}>
          <Mark kind={item.setup ? 'idle' : 'ok'} size={14}/>
          <span>{item.name}<span className="small mute">{item.status}</span></span>
        </button>)}
        {availableExecutor && <p className="executor-add small mute">{t('tools.executor.available', { name: availableExecutor.name })}{' '}
          <button className="link" aria-expanded={adding} onClick={() => setAdding(!adding)}>{t('tools.executor.add')}</button>
        </p>}
      </div>
      {adding && availableExecutor ? <section className="executor-details">
        <h2>{availableExecutor.name}</h2>
        <p>{t('tools.executor.effect')}</p>
        <Boundaries executor={availableExecutor}/>
        <div className="actions">
          <Button disabled={busy} onClick={() => act({ type: 'tools', op: 'addExecutor' })}>{t('tools.executor.confirm')}</Button>
          <Button onClick={() => setAdding(false)}>{t('tools.cancel')}</Button>
        </div>
      </section> : <section aria-label={t('tools.executor.details')} className="executor-details">
        <header>
          <h2>{current.name}</h2>
          <span className="small mute">{/^\d/.test(current.version) ? t('tools.executor.pinned', { version: current.version }) : current.version}</span>
        </header>
        {current.setup ? <p className="tools-notice card">{current.setup}</p> : <Boundaries executor={current}/>}
        {current.update ? <div className="tools-notice card">
          <p className="grow" role="status">{current.tested
            ? t('tools.executor.trialPassed', { version: current.update })
            : t('tools.executor.newVersion')}</p>
          <Button disabled={busy} onClick={() => act({ type: 'tools', op: current.tested ? 'upgrade' : 'trial', name: current.id })}>
            {t(current.tested ? 'tools.executor.switch' : 'tools.executor.trial')}
          </Button>
        </div> : current.tested && <p className="c-ok" role="status">{t('tools.executor.switched', { version: current.version })}</p>}
      </section>}
    </div>
    {problem && <p role="alert" className="c-bad">
      {problem.kind === 'refused' ? refusalText(t, problem.reason) : t(problem.kind === 'stale' ? 'tools.executor.stale' : 'tools.executor.failed')}
    </p>}
  </main>;
}
