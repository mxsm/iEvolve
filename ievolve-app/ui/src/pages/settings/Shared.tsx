import { useReducer, useState, type ReactNode } from 'react';
import type { Route } from '../../app/routes';
import { themes } from '../../app/theme';
import { useBackend, useView } from '../../backend/context';
import { Button } from '../../components/ui';
import type { ExecutorId, GrantMode, Project, ProjectSetting, SharedPreferences, UserPreferences } from '../../domain/generated';
import { refusalText, useT } from '../../i18n';
import { Decisions } from '../manage/Management';
import { NativeSettings } from './NativeSettings';
import './settings.css';

function Field({ title, children }: { title: string; children: ReactNode }) {
  return <label className="settings-option"><span className="grow">{title}</span>{children}</label>;
}

function ProjectOptions({ project, page, refresh }: { project: string; page: string; refresh: () => void }) {
  const t = useT();
  const [version, reload] = useReducer(n => n + 1, 0);
  const { snapshot, error } = useView('projectSettings', { project }, String(version));
  const state = snapshot?.data;
  if (!state) return <p role="status">{t(error ? 'settings.loadFailed' : 'common.loading')}</p>;
  const change = (op: ProjectSetting) => ({ type: 'projectSetting', project, revision: state.revision, change: op } as const);
  return <Decisions project={project} refresh={() => { reload(); refresh(); }}>{act => <>
    {page === '/settings/learning' ? <section className="card settings-block knowledge-record">
        <Field title={t('settings.recall')}><input type="checkbox" checked={state.recall}
          onChange={e => act(change({ op: 'recall', enabled: e.target.checked }))}/></Field>
        {state.learning === null ? <p>{t('settings.learningOff')}</p> : <>
          <Field title={t('settings.learning')}><input type="checkbox" checked={state.learning}
            onChange={e => act(change({ op: 'learning', enabled: e.target.checked }))}/></Field>
          <p className="mute small">{t('settings.learningHint')}</p>
        </>}
        <p className="mute small">{t('settings.retention')}</p>
      </section> : <section className="card settings-block knowledge-record">
        <h2 className="h2">{t('settings.checks')}</h2>
        <code>ievolve-checks.json</code>
        {state.checks.length ? <ul>{state.checks.map((name, i) => <li key={i}>{name}</li>)}</ul> : <p>{t('settings.noChecks')}</p>}
        <p>AGENTS.md · {t(state.instructions ? 'settings.yes' : 'settings.no')}</p>
        <p className="mute small">{t('settings.copyHint')}</p>
        <form key={state.revision} className="knowledge-controls" onSubmit={event => {
          event.preventDefault();
          const lines = String(new FormData(event.currentTarget).get('folders') ?? '');
          act(change({ op: 'folders', paths: lines.split('\n').map(p => p.trim()).filter(Boolean) }));
        }}>
          <label htmlFor="folders">{t('settings.folders')}</label>
          <textarea id="folders" name="folders" className="mono" rows={4} defaultValue={state.folders.join('\n')}/>
          <Button type="submit">{t('settings.replace')}</Button>
        </form>
      </section>}
  </>}</Decisions>;
}

function Editor({ profile, page, report }: {
  profile: SharedPreferences; page: string; report: (text: string) => void;
}) {
  const t = useT();
  const backend = useBackend();
  const [draft, set] = useState(profile.values);
  const [busy, setBusy] = useState(false);
  const update = (change: Partial<UserPreferences>) => { set({ ...draft, ...change }); report(''); };
  const save = async () => {
    if (busy) return;
    setBusy(true);
    try {
      const result = await backend.act({ type: 'configure', revision: profile.revision, values: draft });
      report(result.kind === 'done' ? t('memory.updated') : result.kind === 'stale' ? t('memory.staleReview') : refusalText(t, result.reason));
    } catch { report(t('common.failed')); }
    finally { setBusy(false); }
  };
  return <fieldset disabled={busy} className="knowledge-controls settings-block" data-settings-form>
    <section className="card knowledge-record">
      <p className="mute small">{t('settings.shared')}</p>
      {page === '/settings/general' ? <>
        <Field title={t('settings.sendKey')}><select value={draft.modifiedEnter ? 'modified' : 'plain'} onChange={e => update({ modifiedEnter: e.target.value === 'modified' })}>
          <option value="plain">Enter</option><option value="modified">Ctrl+Enter</option>
        </select></Field>
        <Field title={t('settings.during')}><select value={draft.queue ? 'queue' : 'steer'} onChange={e => update({ queue: e.target.value === 'queue' })}>
          <option value="steer">{t('settings.steer')}</option><option value="queue">{t('settings.queue')}</option>
        </select></Field>
        <Field title={t('settings.defaultExecutor')}><select disabled={draft.startup === 'readOnly'} value={draft.executor} onChange={e => {
          const executor = e.target.value as ExecutorId;
          update({ executor, mode: executor === 'native' ? draft.mode : 'each' });
        }}>
          <option value="native">{t('home.native')}</option><option value="dsh">DSH</option><option value="codex">Codex</option><option value="pi">Pi</option>
        </select></Field>
        <Field title={t('settings.grant')}><select disabled={draft.startup === 'readOnly'} value={draft.mode} onChange={e => update({ mode: e.target.value as GrantMode })}>
          <option disabled={draft.executor !== 'native'} value="read">{t('home.read')}</option><option value="each">{t('home.each')}</option>
        </select></Field>
        <Field title={t('settings.tray')}><input type="checkbox" checked={draft.closeToTray} onChange={e => update({ closeToTray: e.target.checked })}/></Field>
      </> : <>
        <Field title={t('settings.theme')}><select value={draft.theme} onChange={e => update({ theme: e.target.value })}>
          {themes.map(th => <option key={th.key} value={th.key}>{t(th.name)}</option>)}
        </select></Field>
        <Field title={t('settings.textSize')}><select value={draft.size} onChange={e => update({ size: Number(e.target.value) })}>
          {[90, 100, 110, 125].map(n => <option value={n} key={n}>{n}%</option>)}
        </select></Field>
        <Field title={t('settings.reduceMotion')}><input type="checkbox" checked={draft.reduceMotion} onChange={e => update({ reduceMotion: e.target.checked })}/></Field>
        <Field title={t('settings.notifyApproval')}><input type="checkbox" checked={draft.notifyApproval} onChange={e => update({ notifyApproval: e.target.checked })}/></Field>
        <Field title={t('settings.taskFinished')}><input type="checkbox" checked={draft.notifyCompletion} onChange={e => update({ notifyCompletion: e.target.checked })}/></Field>
        <Field title={t('settings.taskFailed')}><input type="checkbox" checked={draft.notifyFailure} onChange={e => update({ notifyFailure: e.target.checked })}/></Field>
      </>}
    </section>
    <div className="actions"><Button disabled={busy} variant="primary" onClick={save}>{t('settings.save')}</Button></div>
  </fieldset>;
}

export function Shared({ projects, route, prefs, error, refresh }: {
  projects: Project[]; route: Route; prefs?: SharedPreferences; error?: string; refresh: () => void;
}) {
  const t = useT();
  const [selected, choose] = useState('');
  const [notice, report] = useState('');
  const project = projects.find(p => p.id === selected)?.id ?? projects[0]?.id;
  const page = route.path;
  if (page === '/settings/model') {
    return prefs ? <NativeSettings projects={projects} prefs={prefs} initial={route.project}/> :
      <main className="state-page" role="status">{t(error ? 'settings.loadFailed' : 'common.loading')}</main>;
  }
  const scoped = page === '/settings/learning' || page === '/settings/project' || page === '/settings/data';
  return <main className="page settings-page knowledge scroll" data-ready>
    <header className="page-head"><h1>{route.title}</h1>
      {scoped && project && <select aria-label={t('nav.project')} value={project} onChange={e => choose(e.target.value)}>
        {projects.map(p => <option value={p.id} key={p.id}>{p.name}</option>)}
      </select>}
    </header>
    {notice && <p role="status">{notice}</p>}
    {!prefs ? <p role="status">{t(error ? 'settings.loadFailed' : 'common.loading')}</p> :
      page === '/settings/data' ?
        <Details project={project}/> :
        !scoped ? <Editor key={prefs.revision} page={page} profile={prefs} report={report}/> :
        project ? <><p>{t('settings.projectReview')}</p><ProjectOptions key={project} page={page} project={project} refresh={refresh}/></> :
        <p>{t('nav.noProjects')}</p>}
  </main>;
}

function Details({ project }: { project?: string }) {
  const t = useT();
  const [version, reload] = useReducer(n => n + 1, 0);
  const result = useView('userData', {}, String(version));
  const data = result.snapshot?.data;
  if (!data) return <p role="status">{t(result.error ? 'settings.loadFailed' : 'common.loading')}</p>;
  return <section className="card settings-block knowledge-record" data-profile>
    <h2 className="h2">{t('settings.diagnosis')}</h2>
    <p>{t('settings.profilePath')}</p><code>{data.directory}</code>
    <p>{data.bytes === null ? t('settings.unknown') : t('settings.bytes', { value: data.bytes })}</p>
    {project ? <Updates key={project} project={project} version={String(version)} reload={reload}/> : <p>{t('nav.noProjects')}</p>}
    <Button onClick={reload}>{t('memory.reload')}</Button>
  </section>;
}

function Updates({ project, version, reload }: { project: string; version: string; reload: () => void }) {
  const t = useT();
  const view = useView('updates', {project}, version);
  const state = view.snapshot?.data;
  if (!state) return <p role="status">{t(view.error ? 'settings.loadFailed' : 'common.loading')}</p>;
  const allowed = state.configured && state.authorized;
  return <div data-desktop-updates>
    <h2 className="h2">{t('settings.updateHeading')} · {state.current}</h2>
    {state.failed && <p role="alert">{t('settings.updateFail')}</p>}
    <p className="mute small">{t(!state.configured ? 'settings.manualUpdate' : !state.authorized ? 'settings.updateAccess' : 'settings.updateSource')}</p>
    {(state.enabled || allowed) && <Decisions project={project} refresh={reload}>{act => <>
      <label className="actions"><input type="checkbox" checked={state.enabled} onChange={e =>
        act({type:'updates', project, op:e.target.checked ? 'enable' : 'disable'})}/>{t('settings.updateAuto')}</label>
      {allowed && <div className="actions">
        <Button onClick={() => act({type:'updates', project, op:'check'})}>{t('settings.updateCheck')}</Button>
        {state.available && <Button onClick={() => act({type:'updates', project, op:'install'})}>
          {t('settings.updateInstall', {version:state.available})}</Button>}
      </div>}
    </>}</Decisions>}
  </div>;
}
