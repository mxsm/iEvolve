import { useState } from 'react';
import { href } from '../../app/routes';
import { useBackend } from '../../backend/context';
import { LanguageSelector } from '../../components/LanguageSelector';
import { Button, Icon } from '../../components/ui';
import type { Project, SharedPreferences, ProviderStatus } from '../../domain/generated';
import { displayName, knownEffort, providerName } from '../../domain/native';
import { useT } from '../../i18n';
import { actionProblem, nextStep, ProjectPicker, ProjectReview, ProviderMark, useConnections } from '../native/Connections';
import { useOpenFolder } from '../native/useOpenFolder';
import './first-run.css';

type Props = { prefs: SharedPreferences; projects: Project[]; initial?: string };

export function FirstRun({ prefs, projects, initial }: Props) {
  const t = useT();
  const backend = useBackend();
  const [selected, select] = useState(initial);
  const project = (selected ? projects.find(p => p.id === selected) : projects[0])?.id;
  const folder = useOpenFolder(select);
  const { data, pending, notice, error, run } = useConnections(project);
  const [saving, save] = useState(false);
  const [problem, report] = useState('');
  const busy = saving || !!pending || folder.busy;
  const checked = prefs.values.startup === 'local' || prefs.values.startup === 'fileReview';
  const options: Record<string, string> = project ? { project } : {};

  async function skip(draft: boolean) {
    if (busy) return;
    save(true);
    report('');
    try {
      if (prefs.values.startup === 'initial') {
        const result = await backend.act({ type: 'finishSetup', readOnly: true, project: project ?? null, revision: prefs.revision });
        if (result.kind !== 'done') { report(actionProblem(t, result)); return; }
      }
      location.hash = draft ? href('/', { ...options, scene: 'readonly' }) : href('/settings/model', options);
    } catch { report(t('common.failed')); }
    finally { save(false); }
  }

  async function connect({ provider }: ProviderStatus) {
    report('');
    folder.clear();
    if (!project || busy) return;
    const connected = await run(provider, undefined, checked ? undefined : current =>
      backend.act({type:'completeNativeSetup', project, provider, revision:current.revision, preferences:prefs.revision}));
    if (connected) location.hash = href(checked ? '/settings/model' : '/', {project});
  }

  return <main className="first-run scroll" data-setup data-ready>
    <div className="first-run-layout">
      <aside>
        <h2>{t('native.workspace')}</h2>
        <p>{t('native.projectIntro')}</p>
        <ol>
          <li aria-current={!project ? 'step' : undefined}>
            <span aria-hidden="true">{project ? <Icon name="check" size={15}/> : 1}</span>{t('native.chooseProject')}
          </li>
          <li aria-current={project ? 'step' : undefined}>
            <span aria-hidden="true">2</span>{t('native.setup')}
          </li>
        </ol>
        <p className="small"><Icon name="lock" size={15}/>{t('native.laterSettings')}</p>
      </aside>
      <div className="first-run-body">
        <LanguageSelector compact/>
        <h1>{t(project ? 'native.title' : 'native.firstProject')}</h1>
        <p className="mute">{t(!project ? 'native.reviewBeforeSending' : checked ? 'native.keep' : 'native.readOnly')}</p>
        <section className="first-folder">
          <h2>{t('native.folder')}</h2>
          <ProjectPicker project={project} projects={projects} disabled={busy}
            choose={id => { select(id); report(''); folder.clear(); }}
            open={() => { report(''); void folder.browse(); }}/>
          {selected && !project && !folder.busy && <p role="alert">{t('native.changed')}</p>}
        </section>
        {project && <>
          {data ? <section className="first-models">
            <h2>{t('native.connections')}</h2>
            <div className="first-providers" aria-busy={!!pending}>
              {data.providers.map(row => {
                const level = data.profiles.find(p => p.name === row.defaultModel)?.defaultEffort;
                return <button key={row.provider} disabled={busy || (!row.configured && !row.next)}
                  aria-describedby="first-scope" onClick={() => void connect(row)}>
                  <ProviderMark provider={row.provider}/>
                  <span><strong>{providerName[row.provider]}</strong>
                    <small>{displayName(row.defaultModel)}{level && knownEffort(level) && ' · ' + t(`home.levels.${level}`)}</small>
                  </span>
                  <span className="first-next small" data-ready-provider={row.configured}>
                    {row.configured && <Icon name="check" size={15}/>}{t(nextStep(row))}
                  </span>
                  <Icon name="right" size={17}/>
                </button>;
              })}
            </div>
          </section> : !error && <p role="status">{t('common.loading')}</p>}
          <p className="first-scope small mute" id="first-scope">
            <Icon name="shield" size={18}/>
            <span>{t('native.one')} {!checked && t('native.setDefault')}</span>
          </p>
          <ProjectReview key={project} project={project} busy={!!pending}/>
        </>}
        {problem || folder.error ? <p role="alert">{problem || folder.error}</p> : notice}
        <div className="first-actions">
          <button data-setup-read disabled={busy} onClick={() => void skip(false)}>{t('native.skip')}<Icon name="right" size={14}/></button>
          {prefs.values.startup !== 'initial' && !busy
            ? <a href={href('/', options)}>{t('setup.back')}</a>
            : project && <Button disabled={busy} onClick={() => void skip(true)}><Icon name="eye" size={16}/>{t('native.draftOnly')}</Button>}
        </div>
      </div>
    </div>
  </main>;
}
