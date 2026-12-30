import { useState } from 'react';
import { href } from '../../app/routes';
import { useBackend } from '../../backend/context';
import { LanguageSelector } from '../../components/LanguageSelector';
import { Icon } from '../../components/ui';
import type { Project, SharedPreferences, ProviderStatus } from '../../domain/generated';
import { displayName, knownEffort, providerName } from '../../domain/native';
import { useT } from '../../i18n';
import { HomeEmblem } from '../home/HomeEmblem';
import { actionProblem, nextStep, ProjectPicker, ProjectReview, ProviderMark, useConnections } from '../native/Connections';
import './first-run.css';

type Props = { prefs: SharedPreferences; projects: Project[]; initial?: string };

export function FirstRun({ prefs, projects, initial }: Props) {
  const t = useT();
  const backend = useBackend();
  const [selected, select] = useState(initial);
  const project = projects.find(p => p.id === selected)?.id ?? projects[0]?.id;
  const { data, pending, notice, error, run } = useConnections(project);
  const [saving, save] = useState(false);
  const [problem, report] = useState('');
  const busy = saving || !!pending;
  const checked = prefs.values.startup === 'checked' || prefs.values.startup === 'fileReview';
  const options: Record<string, string> = project ? {project} : {};

  async function chooseOrSkip(open: boolean) {
    if (busy) return;
    save(true);
    report('');
    try {
      if (open || prefs.values.startup === 'initial') {
        const result = await backend.act(open ? {type:'chooseProject'} :
          {type:'finishSetup', readOnly:true, project:project ?? null, revision:prefs.revision});
        if (result.kind !== 'done') { report(actionProblem(t, result)); return; }
      }
      if (open) select(undefined);
      else location.hash = href('/settings/model', options);
    } catch { report(t('common.failed')); }
    finally { save(false); }
  }

  async function connect({ provider }: ProviderStatus) {
    report('');
    if (!project || busy) return;
    const connected = await run(provider, undefined, checked ? undefined : current =>
      backend.act({type:'completeNativeSetup', project, provider, revision:current.revision, preferences:prefs.revision}));
    if (connected) location.hash = href(checked ? '/settings/model' : '/', {project});
  }

  return <main className="first-run scroll" data-setup data-ready>
    <aside><LanguageSelector compact/></aside>
    <div className="first-run-body">
      <HomeEmblem/>
      <h1>{t(project ? 'native.title' : 'native.firstProject')}</h1>
      <p className="mute">{t(!project ? 'native.projectIntro' : checked ? 'native.keep' : 'native.readOnly')}</p>
      <ProjectPicker project={project} projects={projects} disabled={busy}
        choose={id => { select(id); report(''); }} open={() => void chooseOrSkip(true)}/>
      {project && <>
        {data ? <div className="first-providers" aria-busy={!!pending}>
          {data.providers.map(row => {
            const level = data.profiles.find(p => p.name === row.defaultModel)?.defaultEffort;
            return <button key={row.provider} disabled={busy || (!row.configured && !row.next)}
              aria-describedby="first-scope" onClick={() => void connect(row)}>
              <ProviderMark provider={row.provider}/>
              <span><strong>{providerName[row.provider]}</strong>
                <small>{displayName(row.defaultModel)}{level && knownEffort(level) && ' · ' + t(`home.levels.${level}`)} · {t(nextStep(row))}</small>
              </span>
              <Icon name="right" size={17}/>
            </button>;
          })}
        </div> : !error && <p role="status">{t('common.loading')}</p>}
        <p className="first-scope small mute" id="first-scope">
          <Icon name="lock" size={15}/> {t('native.one')}
          {!checked && <span>{t('native.setDefault')}</span>}
        </p>
        <ProjectReview key={project} project={project} busy={!!pending}/>
      </>}
      {problem ? <p role="alert">{problem}</p> : notice}
      <div className="first-actions">
        <button data-setup-read disabled={busy} onClick={() => void chooseOrSkip(false)}>{t('native.skip')}</button>
        {prefs.values.startup !== 'initial' && !busy && <a href={href('/', options)}>{t('setup.back')}</a>}
      </div>
    </div>
  </main>;
}
