import { useState } from 'react';
import { useBackend, useView } from '../backend/context';
import { LanguageSelector } from '../components/LanguageSelector';
import { ProjectWelcome } from '../pages/setup/ProjectWelcome';
import { useT } from '../i18n';
import { Drafts } from '../pages/home/drafts';
import { Home } from '../pages/home/Home';
import { AccessSetup } from '../pages/setup/AccessSetup';
import { FirstRun } from '../pages/setup/FirstRun';
import { Knowledge } from '../pages/manage/Knowledge';
import { Equipment } from '../pages/manage/Equipment';
import { Permissions } from '../pages/manage/Permissions';
import { Subtasks } from '../pages/monitor/Subtasks';
import { Overview } from '../pages/monitor/Overview';
import { Evidence } from '../pages/monitor/Evidence';
import { Workers } from '../pages/monitor/Workers';
import { Workspace } from './Workspace';
import { DesktopFrame } from './DesktopFrame';
import { TitleBar } from './TitleBar';
import { Defaults } from './shared';
import { Shared } from '../pages/settings/Shared';
import { href, isDestination, useRoute, type Route } from './routes';
import { usePreferences } from './preferences';
import { useTheme } from './theme';

function History({ id, toolbar, readOnly, panel }: { id: string; panel?: string; toolbar: HTMLElement | null; readOnly: boolean }) {
  const t = useT();
  const { snapshot, error } = useView('session', { id });
  if (!snapshot) return <main className="state-page" role="status">{error ?? t('common.loading')}</main>;
  const initialPanel = panel === 'review' || panel === 'check' ? panel : undefined;
  return <Workspace initialPanel={initialPanel} session={snapshot.data} toolbar={toolbar} sequence={snapshot.seq} readOnly={readOnly}
    notice={!snapshot.data.items.length && <p className="mute">{t('nav.noReplies')}</p>}/>;
}

/** Keep unfinished pages out of both navigation and direct hash routes. */
export function RuntimeApp() {
  const backend = useBackend();
  const t = useT();
  const requested = useRoute();
  const [drafts] = useState(() => new Drafts());
  const prefs = useView('preferences', {}, requested.path);
  const shared = prefs.snapshot?.data;
  const profile = shared?.values;
  useTheme(!profile ? undefined : profile.theme === 'dark' || profile.theme === 'light' ? profile.theme : 'system');
  usePreferences(profile);
  const readDraft = requested.path === '/' && requested.scene === 'readonly';
  const settings = requested.section === 'settings' || requested.path === '/manage/access';
  const monitor = requested.section === 'monitor';
  const equipment = requested.path === '/manage/executors' || requested.path === '/manage/mcp';
  const permissions = requested.path === '/manage/skills';
  const knowledge = requested.section === 'manage';
  const [attempt, retry] = useState(0);
  const { snapshot, error } = useView('projects', {}, String(attempt));
  const raw = snapshot?.data ?? [];
  // The fast catalogue uses opaque journal IDs. The overview already supplies
  // the redacted first line. Never persist a copy of the user's prompt.
  const ids = raw.flatMap(p => p.sessions.filter(s => /^[a-f0-9]{24,}$/i.test(s.name) && s.id.endsWith(s.name)).map(s => s.id));
  const titles = useView('overview', ids.length ? {} : undefined, JSON.stringify(ids));
  const names = new Map(titles.snapshot?.data?.tasks.map(row => [row.id,row.caption]));
  const projects = ids.length ? raw.map(p => ({...p, sessions:p.sessions.map(s => {
    const caption = names.get(s.id);
    return caption && s.id.endsWith(s.name) ? {...s,name:caption} : s;
  })})) : raw;
  const destination = isDestination(requested.path);
  const route: Route = requested.id || requested.path === '/history' || destination || monitor || knowledge || settings ? requested :
    { section: 'develop', path: '/', project: requested.project, title: t(!projects.length ? 'nav.projectOpen' :
      readDraft || profile?.startup === 'readOnly' ? 'native.readSession' : 'nav.newSession') };
  const [toolbar, setToolbar] = useState<HTMLDivElement | null>(null);
  const [failed, fail] = useState(false);
  const available = projects.filter(p => p.id && p.available);
  const scoped = settings || destination || requested.section === 'manage' || readDraft;
  const selected = available.find(p => p.id === requested.project) ?? (scoped && requested.project ? undefined :
    (monitor && available.find(p => p.sessions.some(s => s.id === requested.project)) || available[0]));
  const project = projects.find(p => p.sessions.some(s => s.id === route.id));
  const session = project?.sessions.find(s => s.id === route.id);
  async function forget(id: string) {
    const result = await backend.act({ type: 'forgetProject', id });
    fail(result.kind !== 'done');
    if (result.kind === 'done') {
      drafts.forget(id);
      if (project?.id === id || selected?.id === id) location.hash = href('/');
    }
  }
  if (shared && (profile?.startup === 'initial' || requested.path === '/setup')) {
    return <div className="app setup-window"><div className="main">
      <TitleBar live/>
      {profile?.startup !== 'initial' && requested.scene === 'access'
        ? <AccessSetup key={requested.project} projects={available} prefs={shared} route={requested}
          enabled={id => drafts.enableEditing(id)}/>
        : <FirstRun key={requested.project} projects={available} prefs={shared} initial={requested.project}/>}
    </div></div>;
  }
  return <Defaults value={profile}><DesktopFrame route={route} projects={projects} project={project ?? selected}
    toolbar={setToolbar} forget={forget} readOnly={profile?.startup === 'readOnly'}
    actions={route.section !== 'develop' && <>
      <a className="tool-btn small" href={href('/setup', selected?.id ? {project:selected.id} : {})}>{t('native.setup')}</a>
      {!settings && !equipment && !permissions && selected && <LanguageSelector compact/>}
    </>}
    notice={failed && <p role="alert">{t('common.failed')}</p>}>
      {settings ? <Shared projects={available} route={route} prefs={shared} error={prefs.error}/> :
        permissions ? <Permissions projects={available}/> :
        equipment ? <Equipment projects={available} servers={route.path === '/manage/mcp'}/> :
        knowledge ? <Knowledge projects={available} route={route}/> :
        route.path === '/monitor' ? <Overview revision={JSON.stringify(projects)}/> :
        route.path === '/monitor/subtasks' ? <Subtasks key={requested.project} initial={route.project} revision={JSON.stringify(projects)}/> :
        route.path === '/monitor/compare' ? <Workers projects={available} initial={selected?.id}/> :
        route.path === '/monitor/delivery' ? <Evidence key={requested.project} projects={projects} initial={requested.project} error={error}/> :
        session ? <History key={session.id} panel={route.scene} id={session.id} toolbar={toolbar} readOnly={profile?.startup === 'readOnly'}/> :
        selected?.id ? <Home live drafts={drafts} filesOnly={profile?.startup === 'fileReview'} readOnly={profile?.startup === 'readOnly' || readDraft} key={selected.id} project={selected.id} projects={available}/> :
        <ProjectWelcome key={route.project} failed={!!error} loading={!snapshot && !error}
          unavailable={!!(readDraft && route.project) || !!projects.length} retry={() => retry(value => value + 1)}/>}
  </DesktopFrame></Defaults>;
}
