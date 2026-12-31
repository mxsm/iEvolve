import { useState } from 'react';
import { href } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { LanguageSelector } from '../../components/LanguageSelector';
import { Button, Icon } from '../../components/ui';
import { type SetupAction, type SetupData } from '../../domain/setup';
import { refusalText, useT } from '../../i18n';
import { SetupHeading } from './AccessSetup';
import './setup.css';

type Choose = (operation: SetupAction['op']) => void;

function Preferences({ data, choose }: { data: SetupData; choose: Choose }) {
  const t = useT();
  return <div className="setup-preferences">
    <section>
      <h2><Icon name="cpu"/>{t('setup.model')}</h2>
      <p>{t('setup.modelFound')}</p>
      <code>{data.model}</code>
      <p className="small mute">{data.server}</p>
      <Button onClick={() => choose('model')}>{t('setup.changeModel')}</Button>
    </section>
    <section>
      <h2><Icon name="folder"/>{t('setup.project')}</h2>
      <code>{data.path}</code>
      <p className="small mute">{t('setup.clean')}</p>
      <Button onClick={() => choose('project')}>{t('setup.changeProject')}</Button>
    </section>
    <section>
      <h2><Icon name="stack"/>{t('setup.learning')}</h2>
      <p className="small mute">{t('setup.learningDescription')}</p>
      <div className="actions">
        <Button aria-pressed={data.learning === true} onClick={() => choose('learn')}>
          {data.learning === true && <Icon name="check" size={15}/>}{t('setup.learn')}
        </Button>
        <Button aria-pressed={data.learning === false} onClick={() => choose('skip')}>
          {data.learning === false && <Icon name="check" size={15}/>}{t('setup.skip')}
        </Button>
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
      <SetupHeading title={t('setup.ready')} explanation={t('setup.sample')}/>
      <Preferences data={data} choose={choose}/>
      {problem && <p className="c-bad" role="alert">
        {typeof problem === 'string' ? t(problem) : refusalText(t, problem.reason)}
      </p>}
      <footer>
        <p className="small mute"><Icon name="lock" size={16}/>{t('setup.privacy')}</p>
        <Button disabled={busy} onClick={() => choose('readonly')}>{t('setup.readonlyAction')}</Button>
        <Button disabled={busy} variant="primary" size="l" onClick={() => choose('start')}>
          {t(data.readOnly ? 'setup.exitReadOnly' : 'setup.start')}<Icon name="arrow" size={17}/>
        </Button>
      </footer>
    </div>
  </main>;
}
