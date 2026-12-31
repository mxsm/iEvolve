import { useState, type ReactNode } from 'react';
import { href } from '../../app/routes';
import { useDefaults } from '../../app/shared';
import { useBackend, useView } from '../../backend/context';
import { Button, Icon, Mark } from '../../components/ui';
import type { Action, ProjectSetting, ProjectSettings, UpdateStep } from '../../domain/generated';
import { providerName } from '../../domain/native';
import { useT } from '../../i18n';
import { NetworkPermissions } from '../manage/Permissions';
import { actionProblem, ProjectReview, useConnections } from '../native/Connections';
import { Disclosure, PageHeading, PreferencesSection, Toggle } from './Preferences';

type Props = { page:string; project?:string; name?:string; picker:(busy:boolean) => ReactNode };
type Change = { busy:boolean; submit:(action:Action) => void };

export function ProjectPreferences({ page, project, name, picker }: Props) {
  const t = useT();
  const backend = useBackend();
  const [saving, setSaving] = useState(false);
  const [message, report] = useState('');
  const access = page === '/manage/access';
  const data = page === '/settings/data';
  const learning = page === '/settings/learning';
  const mode = data ? 'data' : learning ? 'learning' : 'project';
  const connection = useConnections(mode === 'project' ? project : undefined);
  const busy = saving || !!connection.pending;
  async function submit(action: Action) {
    if (busy || !project) return;
    setSaving(true);
    report('');
    try {
      const result = await backend.act(action);
      report(result.kind === 'done' ? t('native.saved') : actionProblem(t,result));
    } catch { report(t('common.failed')); }
    finally { setSaving(false); }
  }
  const change = {busy,submit};
  return <main className="preferences scroll" data-ready>
    <div className="pref-content">
      <PageHeading title={t(access ? 'nav.access' : data ? 'nav.data' : learning ? 'nav.learning' : 'nav.projectSettings')}
        detail={t(access ? 'tools.accessHint' : `native.${mode}Description`)}
        badge={data ? undefined : name} control={access ? picker(busy) : undefined}/>
      {access && project && <FileAccess project={project}/>}
      {data && <Storage/>}
      <PreferencesSection heading={t(data ? 'settings.updateHeading' : learning ? 'native.thisProject' : 'native.outgoing')}
        scope={access ? undefined : picker(busy)}>
        {!project ? <p className="pref-note">{t('native.pickProject')}</p> :
          data ? <Updates project={project} {...change}/> :
          learning ? <ProjectOptions project={project} learning {...change}/> : <>
            {connection.data?.providers.map(row =>
              <Disclosure key={row.provider} title={providerName[row.provider]} icon={row.provider === 'openai' ? 'cloud' : 'depth'}
                note={t(row.granted ? 'native.grantsHint' : 'native.deniedHint')}
                status={<span className={row.granted ? 'c-ok' : 'mute'}><Mark kind={row.granted ? 'ok' : 'idle'}/>
                  {t(row.granted ? 'access.granted' : 'native.denied')}</span>}>
                <p>{row.host}</p><p className="small mute">{t('native.noOther')}</p>
                <div className="actions">
                  <Button disabled={busy || !row.operations.includes(row.granted ? 'revoke' : 'grant')}
                    onClick={() => { report(''); void connection.run(row.provider,row.granted ? 'revoke' : 'grant'); }}>
                    {t(row.granted ? 'native.revoke' : 'native.allow')}
                  </Button>
                  <a className="tool-btn" href={href('/settings/model',{project})}>{t('native.connections')}</a>
                </div>
              </Disclosure>)}
            {!connection.data && !connection.error && <p role="status" className="pref-note">{t('common.loading')}</p>}
            <Network project={project} {...change}/>
          </>}
      </PreferencesSection>
      {connection.notice}
      {(saving || message) && <p role="status" className="small">{saving ? t('native.waiting') : message}</p>}
      {project && <ProjectReview project={project} busy={busy}/>}
      {access && project && <a className="pref-related" href={href('/settings/model', {project})}>
        <Icon name="cloud"/>{t('tools.modelLink')}<Icon name="right" size={16}/>
      </a>}
      {project && mode === 'project' && !access && <ProjectOptions project={project} name={name} {...change}/>}
      {learning && <div className="pref-inset"><h2>{t('native.evidence')}</h2><p className="small mute">{t('settings.retention')}</p></div>}
      {data && <a className="pref-related" href={href('/history', project ? {project} : {})}>
        <Icon name="clock"/>{t('settings.relatedHistory')}<Icon name="right" size={16}/>
      </a>}
      {learning && project && <a className="pref-related" href={href('/manage/packs', {project})}>
        <Icon name="pack"/>{t('nav.packs')}<Icon name="right" size={16}/>
      </a>}
    </div>
  </main>;
}

function FileAccess({ project }: { project: string }) {
  const t = useT();
  const startup = useDefaults()?.startup;
  const setup = href('/setup', { project, scene: 'access', source: 'permissions' });
  return <PreferencesSection heading={t('tools.filesAndCommands')} scope={<span className="small mute">{t('native.global')}</span>}>
    <a className="pref-row" href={href('/', { project, scene: 'readonly' })}>
      <Icon name="eye"/><span>{t('tools.readSession')}<small>{t('tools.readDescription')}</small></span>
      <span className="pref-end">{t('tools.openRead')}<Icon name="right" size={16}/></span>
    </a>
    <a className="pref-row" href={setup}>
      <Icon name="terminal"/><span>{t('tools.runCommand')}<small>{t('tools.commandNote')}</small></span>
      <span className="pref-end">{t(startup === 'local' ? 'tools.onApproval' : 'tools.noCommand')}<Icon name="right" size={16}/></span>
    </a>
    <a className="pref-row" href={setup}>
      <Icon name="edit"/><span>{t('tools.writeFiles')}<small>{t('tools.writeHint')}</small></span>
      <span className="pref-end">{t(startup === 'local' || startup === 'fileReview' ? 'tools.onApproval' : 'tools.noCommand')}
        <Icon name="right" size={16}/></span>
    </a>
  </PreferencesSection>;
}

function Network({ project, busy, submit }: {project:string} & Change) {
  const t = useT();
  const { snapshot, error } = useView('projectAccess',{project});
  const data = snapshot?.data;
  if (!data) return <p className="pref-note">{t(error ? 'settings.loadFailed' : 'common.loading')}</p>;
  return <NetworkPermissions key={data.revision} data={data} busy={busy}
    submit={change => submit({type:'manageAccess',project,revision:data.revision,change})}/>;
}

function ProjectOptions({ project, name, learning, busy, submit }: {
  project:string; name?:string; learning?:boolean;
} & Change) {
  const t = useT();
  const { snapshot, error } = useView('projectSettings',{project});
  const state = snapshot?.data;
  if (!state) return <p className="pref-note" role="status">{t(error ? 'settings.loadFailed' : 'common.loading')}</p>;
  const apply = (change:ProjectSetting) => submit({type:'projectSetting',project,revision:state.revision,change});
  if (learning) return <>
    <Toggle icon="memory" title={t('settings.recall')} value={state.recall} disabled={busy}
      change={enabled => apply({op:'recall',enabled})}/>
    {state.learning === null ? <p className="pref-note">{t('settings.learningOff')}</p> :
      <Toggle icon="stack" title={t('settings.learning')} value={state.learning} disabled={busy}
        change={enabled => apply({op:'learning',enabled})}/>}
    <p className="pref-note small">{t('native.learningDefault')} {t('settings.learningHint')}</p>
    <a href={href('/manage/memory',{project})} className="pref-row">
      <Icon name="book"/><span>{t('nav.projectMemory')}</span><Icon name="right" size={16}/>
    </a>
  </>;
  return <>
    <PreferencesSection heading={t('native.requirements')} scope={<span className="small mute">{name}</span>}>
      <div className="pref-row pref-static" data-pass={state.instructions}>
        <Icon name="doc"/><span>{t('native.instructions')}<small>AGENTS.md</small></span>
        <span><Mark kind={state.instructions ? 'ok' : 'idle'} size={15}/>{t(state.instructions ? 'native.found' : 'native.absent')}</span>
      </div>
      <Disclosure icon="task" title={t('native.checks')} note="ievolve-checks.json"
        status={<span>{state.checks.length || t('native.notSet')}</span>}>
        {state.checks.length ? <ul>{state.checks.map((check,i) => <li key={i}><code>{check}</code></li>)}</ul>
          : <p>{t('settings.noChecks')}</p>}
        <p className="small mute">{t('settings.copyHint')}</p>
      </Disclosure>
    </PreferencesSection>
    <PreferencesSection heading={t('nav.localAccess')} scope={<span className="small mute">{t('native.global')}</span>}>
      <a className="pref-row" href={href('/setup',{scene:'access',project,source:'project'})}>
        <Icon name="shieldok"/><span>{t('native.access')}</span><Icon name="right" size={16}/>
      </a>
      <Folders settings={state} busy={busy} apply={apply}/>
    </PreferencesSection>
  </>;
}

function Folders({ settings, busy, apply }: { settings:ProjectSettings; busy:boolean; apply:(change:ProjectSetting) => void }) {
  const t = useT();
  return <Disclosure icon="folder" title={t('native.dependency')} note={t('native.accessScope')}
    status={<span>{settings.foldersNeedReview ? t('settings.reviewRequired') : settings.folders.length}</span>}>
    {settings.foldersNeedReview && <p role="alert">{t('settings.reviewFolders')}</p>}
    <form key={settings.revision} onSubmit={event => {
      event.preventDefault();
      const lines = String(new FormData(event.currentTarget).get('folders') ?? '');
      apply({op:'folders',paths:lines.split('\n').map(p => p.trim()).filter(Boolean)});
    }}>
      <label htmlFor="folders">{t('settings.folders')}</label>
      <textarea id="folders" name="folders" disabled={busy} className="mono" rows={4} defaultValue={settings.folders.join('\n')}/>
      <Button disabled={busy} type="submit">{t('settings.replace')}</Button>
    </form>
  </Disclosure>;
}

function Storage() {
  const t = useT();
  const [version, reload] = useState(0);
  const result = useView('userData', {}, String(version));
  const data = result.snapshot?.data;
  return <PreferencesSection heading={t('settings.diagnosis')} scope={<span className="small mute">{t('native.global')}</span>}>
    {data ? <div data-profile className="pref-inset">
      <div className="pref-value"><span><Icon name="folder" size={16}/>{t('settings.profilePath')}</span><code>{data.directory}</code></div>
      <div className="actions">
        <span>{t('native.totalSize')}</span>
        <span className="small mute">{data.bytes === null ? t('settings.unknown') : t('settings.bytes',{value:data.bytes})}</span>
        <Button size="s" onClick={() => reload(n => n+1)}>{t('memory.reload')}</Button>
      </div>
    </div> : <p className="pref-note">{t(result.error ? 'settings.loadFailed' : 'common.loading')}</p>}
  </PreferencesSection>;
}

function Updates({ project, busy, submit }: { project:string } & Change) {
  const t = useT();
  const view = useView('updates',{project});
  const state = view.snapshot?.data;
  if (!state) return <p role="status" className="pref-note">{t(view.error ? 'settings.loadFailed' : 'common.loading')}</p>;
  const allowed = state.configured && state.authorized;
  const update = (op:UpdateStep) => submit({type:'updates',project,op});
  return <div data-desktop-updates>
    <div className="pref-inset">
      <p>iEvolve · {state.current}</p>
      {state.failed && <p role="alert">{t('settings.updateFail')}</p>}
      <p className="mute small">{t(!state.configured ? 'settings.manualUpdate' : !state.authorized ? 'settings.updateAccess' : 'settings.updateSource')}</p>
      {state.configured && !state.authorized && <a href={href('/settings/project',{project})}>{t('native.accessNote')}</a>}
    </div>
    {(state.enabled || allowed) && <Toggle title={t('settings.updateAuto')} icon="reload" disabled={busy}
      value={state.enabled} change={enabled => update(enabled ? 'enable' : 'disable')}/>}
    {allowed && <div className="pref-inset">
      <div className="actions">
        <Button disabled={busy} onClick={() => update('check')}>{t('settings.updateCheck')}</Button>
        {state.available && <Button disabled={busy} onClick={() => update('install')}>
          {t('settings.updateInstall',{version:state.available})}</Button>}
      </div>
    </div>}
  </div>;
}
