import { useEffect, useReducer, useRef, useState } from 'react';
import { href } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import { LanguageSelector } from '../../components/LanguageSelector';
import { Button, Icon, Mark } from '../../components/ui';
import type { Action, Missing, Project, SharedPreferences } from '../../domain/generated';
import { useT } from '../../i18n';
import { Decisions } from '../manage/Management';
import './setup.css';

export function SetupHeading({ ready, checking, explanation }: { ready: boolean; checking?: boolean; explanation: string }) {
  const t = useT();
  return <header className="setup-heading">
    <span className="setup-signal" data-state={checking ? 'checking' : ready ? 'ready' : 'unavailable'}>
      <Icon name={checking ? 'shield' : ready ? 'shieldok' : 'warn'} size={32} width={1.65}/>
    </span>
    <div>
      <h1 aria-live="polite">{t(checking ? 'setup.checking' : ready ? 'setup.ready' : 'setup.unavailable')}</h1>
      <p className="mute">{explanation}</p>
    </div>
    <LanguageSelector compact/>
  </header>;
}

type Check = { operation: string; passed: boolean; detail: string; target?: string; outcome?: string };
const checkIcons = ['desk', 'key', 'globe', 'folder'] as const;

export function SetupChecks({ label, ready, checks }: { label: string; ready: boolean; checks: Check[] }) {
  const t = useT();
  return <section className="setup-report">
    <header>
      <h2>{label}</h2>
      <span className="small mute">{t('panel.passed', { passed: checks.filter(check => check.passed).length, total: checks.length })}</span>
    </header>
    <ul className="setup-checks" aria-label={label} data-ready={ready}>
      {checks.map((check, index) => <li key={index} data-outcome={check.outcome} data-passed={check.passed}>
        <Icon name={checkIcons[index] ?? 'shield'} size={18}/>
        <span>{check.operation}</span>
        {check.target && <span className="check-target small mute">{check.target}</span>}
        <span className="check-result">
          <Mark kind={check.passed ? 'ok' : 'bad'} size={18}/>
          <span>{check.detail}</span>
          {check.outcome && <span className="sr">{t(check.passed ? 'setup.expected' : 'setup.unexpected')}</span>}
        </span>
      </li>)}
    </ul>
  </section>;
}

const fixes = {
  wsl: ['missingWsl', 'wsl --list --verbose', 'wsl --install -d Ubuntu', 'wsl --set-version <distribution> 2'],
  python: ['missingPython', 'wsl -- sudo apt-get install python3'],
  bubblewrap: ['missingBubblewrap', 'wsl -- sudo apt-get install bubblewrap'],
  inconclusive: ['incomplete'],
} as const;

function Instructions({ missing }: { missing: Missing }) {
  const t = useT();
  const [message, ...commands] = fixes[missing];
  return <div className="setup-instructions">
    <p>{t(`setup.${message}`)}</p>
    {!!commands.length && <p className="mute small">{t('setup.manual')}</p>}
    {!!commands.length && <div className="setup-commands">{commands.map(command => <code key={command}>{command}</code>)}</div>}
  </div>;
}

type Submit = (action: Action) => void;

function ProjectOptions({project, version, cloud, act}: {project: string; version: string; cloud: boolean; act: Submit}) {
  const t = useT();
  const accessView = useView('projectAccess', {project}, version);
  const settingsView = useView('projectSettings', {project}, version);
  const access = accessView.snapshot?.data;
  const settings = settingsView.snapshot?.data;
  if (!settings || !access) return <p role="status" className="small mute">
    {t(accessView.error || settingsView.error ? 'settings.loadFailed' : 'common.loading')}
  </p>;
  const revision = settings.revision;
  return <>
    <div className="setup-access">
      <h3><Icon name="shield"/>{t('nav.access')}</h3>
      <p>{t('setup.consent')}</p>
      {cloud && (settings.allowImport ?
        <Button onClick={() => act({type:'projectSetting', project, revision, change:{op:'importKey'}})}>{t('settings.importKey')}</Button> :
        <Button onClick={() => act({type:'manageAccess', project, revision:access.revision,
          change:{op:'selected', openai:true, search:access.search, domains:access.domains}})}>{t('setup.provider')}</Button>)}
    </div>
    <div className="setup-learning">
      <h3><Icon name="stack"/>{t('nav.learning')}</h3>
      {settings.learning === null ? <p>{t('settings.learningOff')}</p> :
        <label className="actions"><input type="checkbox" checked={settings.learning} onChange={e =>
          act({type:'projectSetting', project, revision, change:{op:'learning', enabled:e.target.checked}})}/>
          {t('setup.learning')}</label>}
      <p className="small mute">{t('settings.learningHint')}</p>
    </div>
  </>;
}

export function FirstRun({prefs, projects}: {prefs: SharedPreferences; projects: Project[]}) {
  const t = useT();
  const backend = useBackend();
  const [selected, select] = useState('');
  const project = projects.find(p => p.id === selected)?.id ?? projects[0]?.id;
  const [version, refresh] = useReducer(n => n + 1, 0);
  const data = useView('userData', {}, String(version)).snapshot?.data;
  const model = data?.profiles.find(p => p.name === prefs.values.model);
  const state = useView('onboarding', {}, String(version)).snapshot?.data;
  const [busy, setBusy] = useState(true);
  const [error, fail] = useState(false);
  const started = useRef(false);
  const inspect = async () => {
    setBusy(true);
    fail(false);
    try {
      const result = await backend.act({type:'inspectSandbox'});
      fail(result.kind !== 'done');
    } catch { fail(true); }
    finally { setBusy(false); refresh(); }
  };
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    void inspect();
  }, []);
  const checks = !busy && !error && state?.checks?.length === 4 ? state.checks : null;
  const passed = !!checks && checks.every(result => result === true);
  const labels = ['desktop', 'ssh', 'network', 'edit'] as const;
  const finish = (readOnly: boolean): Action => ({type:'finishSetup', readOnly, revision:prefs.revision, project:project ?? null});
  function done(action: Action) {
    if (action.type === 'chooseProject') select('');
    if (action.type === 'finishSetup') location.hash = href('/', project ? {project} : {});
  }
  return <main className="setup scroll knowledge" data-ready data-setup>
    <div className="setup-body">
      <SetupHeading checking={busy} ready={passed} explanation={t('setup.temporary')}/>
      {checks ? <SetupChecks label={t('setup.evidence')} ready={passed} checks={labels.map((label, index) => ({
        operation: t(`setup.${label}`), passed: checks[index] === true,
        detail: t(!checks[index] ? 'setup.unexpected' : index === 3 ? 'setup.allowedEdit' : 'setup.blockedAccess'),
      }))}/> : !busy && <Instructions missing={error ? 'inconclusive' : state?.missing ?? 'inconclusive'}/>}
      <div className="setup-settings">
        <h2>{t('nav.settings')}</h2>
        <Decisions key={project} project={project ?? ''} refresh={refresh} onDone={done}>{act => <>
          <div className="setup-controls">
            <div>
              <label><span><Icon name="cpu"/>{t('setup.model')}</span>
                <select value={prefs.values.model} disabled={!data} onChange={e => {
                  const next = data?.profiles.find(p => p.name === e.target.value);
                  if (next) act({type:'configure', revision:prefs.revision, values:{...prefs.values, model:next.name,
                    effort:next.efforts.includes(prefs.values.effort) ? prefs.values.effort : next.efforts[0]!}});
                }}>{data?.profiles.map(p => <option key={p.name}>{p.name}</option>)}</select>
              </label>
              {data && model?.destination !== 'local' && <p className="small mute">{t('settings.credential')} · {t(data.available ? 'settings.present' : 'settings.absent')}</p>}
            </div>
            <div>
              {project && <label><span><Icon name="folder"/>{t('nav.project')}</span>
                <select value={project} onChange={e => select(e.target.value)}>
                  {projects.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
                </select>
              </label>}
              <Button onClick={() => act({type:'chooseProject'})}><Icon name="folderplus" size={17}/>{t('setup.chooseFolder')}</Button>
            </div>
            {project && <ProjectOptions project={project} version={String(version)} cloud={!!model && model.destination !== 'local'} act={act}/>}
          </div>
          <footer>
            {prefs.values.startup !== 'initial' && <a href={href('/')}><Icon name="back" size={16}/>{t('setup.back')}</a>}
            <Button disabled={busy} onClick={inspect}><Icon name="reload" size={16}/>{t('setup.retry')}</Button>
            <span className="mute small">{t('setup.readonlyNote')}</span>
            <Button data-setup-read onClick={() => act(finish(true))}>{t('setup.readonlyAction')}</Button>
            <Button variant="primary" disabled={!passed || !project} onClick={() => act(finish(false))}>{t('setup.start')}<Icon name="arrow" size={17}/></Button>
          </footer>
        </>}</Decisions>
      </div>
    </div>
  </main>;
}
