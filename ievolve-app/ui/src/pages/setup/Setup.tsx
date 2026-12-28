import { useState } from 'react';
import { href } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { LanguageSelector } from '../../components/LanguageSelector';
import { Button, Mark } from '../../components/ui';
import { passed, sandboxReady, type SetupAction, type SetupData } from '../../domain/setup';
import { refusalText, useT } from '../../i18n';
import './setup.css';

const alternatives = ['update', 'wsl', 'docker', 'readonly'] as const;

type Choose = (operation: SetupAction['op']) => void;

function Preferences({ data, choose }: { data: SetupData; choose: Choose }) {
  const t = useT();
  return <div className="setup-preferences">
    <section>
      <h2>{t('setup.model')}</h2>
      <p>{t('setup.modelFound')}</p>
      <code>{data.model}</code>
      <p className="small mute">{data.server}</p>
      <Button onClick={() => choose('model')}>{t('setup.changeModel')}</Button>
    </section>
    <section>
      <h2>{t('setup.project')}</h2>
      <code>{data.path}</code>
      <p className="small mute">{t('setup.clean')}</p>
      <Button onClick={() => choose('project')}>{t('setup.changeProject')}</Button>
    </section>
    <section>
      <h2>{t('setup.learning')}</h2>
      <p className="small mute">{t('setup.learningDescription')}</p>
      <div className="actions">
        <Button aria-pressed={data.learning === true} onClick={() => choose('learn')}>{t('setup.learn')}</Button>
        <Button aria-pressed={data.learning === false} onClick={() => choose('skip')}>{t('setup.skip')}</Button>
      </div>
    </section>
  </div>;
}

export function Setup({ scene }: { scene?: string }) {
  const t = useT();
  const backend = useBackend();
  const { snapshot, error } = useView('setup', { scene });
  const [problem, setProblem] = useState<Refused | 'setup.changed' | 'setup.failed'>();
  const [busy, setBusy] = useState(false);
  if (!snapshot) return <main className="state-page">
    {error && <LanguageSelector compact/>}
    <p role="status">{t(error ? 'setup.loadFailed' : 'setup.loading')}</p>
  </main>;
  const data = snapshot.data;
  const ready = sandboxReady(data.checks);

  async function choose(op: SetupAction['op']) {
    if (busy) return;
    setBusy(true);
    setProblem(undefined);
    try {
      const result = await backend.act({ type: 'setup', scene, op });
      if (result.kind !== 'done') setProblem(result.kind === 'refused' ? result : 'setup.changed');
      else if (op === 'start' || op === 'readonly') location.hash = href('/', { project: data.project });
    } catch {
      setProblem('setup.failed');
    } finally {
      setBusy(false);
    }
  }

  return <main className="setup scroll">
    <div className="setup-body" aria-busy={busy}>
      <header>
        <div className="setup-heading">
          <h1>{t(ready ? 'setup.ready' : 'setup.unavailable')}</h1>
          <LanguageSelector compact/>
        </div>
        <p className="mute">{t('setup.sample', { explanation: ready ? t('setup.safe') : data.reason })}</p>
      </header>
      <ul className="setup-checks" aria-label={t('setup.checks')} data-ready={ready}>
        {data.checks.map((check, index) => <li key={index} data-outcome={check.outcome} data-passed={passed(check)}>
          <span>{check.operation}</span>
          <span className="check-path" aria-hidden="true">
            {check.outcome === 'blocked' && <Mark kind="bad" size={20}/>}
          </span>
          <span className="check-result">
            {check.target}<span className={passed(check) ? 'c-ok' : 'c-bad'}>{check.detail}</span>
            <span className="sr">{t(passed(check) ? 'setup.expected' : 'setup.unexpected')}</span>
          </span>
        </li>)}
      </ul>
      {ready ? <Preferences data={data} choose={choose}/> :
        <div className="setup-alternatives">
          {alternatives.map(op => <section key={op}>
            <h2>{t(`setup.${op}Title`)}</h2>
            <p className="mute small">{t(`setup.${op}Note`)}</p>
            <Button variant={op === 'update' ? 'primary' : 'plain'} onClick={() => choose(op)}>{t(`setup.${op}Action`)}</Button>
          </section>)}
        </div>}
      {(problem || data.notice) && <p className={problem ? 'c-bad' : 'chip'} role={problem ? 'alert' : 'status'}>
        {typeof problem === 'string' ? t(problem) : problem ? refusalText(t, problem.reason) : data.notice}
      </p>}
      <footer>
        <p className="small mute">{t(ready ? 'setup.privacy' : 'setup.restriction')}</p>
        {ready ? <Button variant="primary" size="l" onClick={() => choose('start')}>{t(data.readOnly ? 'setup.exitReadOnly' : 'setup.start')}</Button> :
          <Button size="m" onClick={() => choose('retry')}>{t('setup.retry')}</Button>}
      </footer>
    </div>
  </main>;
}
