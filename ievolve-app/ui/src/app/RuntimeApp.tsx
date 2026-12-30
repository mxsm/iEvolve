import { useLayoutEffect, useRef, useState } from 'react';
import { useBackend, useView } from '../backend/context';
import { LanguageSelector } from '../components/LanguageSelector';
import { Atom, Icon, IconButton } from '../components/ui';
import { useT } from '../i18n';
import { Drafts } from '../pages/home/drafts';
import { Home } from '../pages/home/Home';
import { SandboxSetup } from '../pages/setup/SandboxSetup';
import { FirstRun } from '../pages/setup/FirstRun';
import { Knowledge } from '../pages/manage/Knowledge';
import { Equipment } from '../pages/manage/Equipment';
import { Permissions } from '../pages/manage/Permissions';
import { Overview } from '../pages/monitor/Overview';
import { Evidence } from '../pages/monitor/Evidence';
import { Workers } from '../pages/monitor/Workers';
import { Workspace, WorkspaceTitle } from './Workspace';
import { Sidebar } from './Sidebar';
import { useSidebar } from './SidebarLayout';
import { TitleBar } from './TitleBar';
import { Defaults } from './shared';
import { Shared } from '../pages/settings/Shared';
import { href, parse, useRoute, type Route } from './routes';
import { useTheme, type Theme } from './theme';

function History({ id, toolbar, readOnly }: { id: string; toolbar: HTMLElement | null; readOnly: boolean }) {
  const t = useT();
  const { snapshot, error } = useView('session', { id });
  if (!snapshot) return <main className="state-page" role="status">{error ?? t('common.loading')}</main>;
  return <Workspace session={snapshot.data} toolbar={toolbar} sequence={snapshot.seq} readOnly={readOnly}
    notice={!snapshot.data.items.length && <p className="mute">{t('nav.noReplies')}</p>}/>;
}

/** Keep unfinished pages out of both navigation and direct hash routes. */
export function RuntimeApp() {
  const backend = useBackend();
  const t = useT();
  const address = useRoute();
  const [drafts] = useState(() => new Drafts());
  const alias = address.path === '/manage/access' ? href('/settings/project',address.project ? {project:address.project} : {}) : undefined;
  const requested = alias ? parse(alias) : address;
  const returnTo = useRef<string | undefined>(undefined);
  useLayoutEffect(() => {
    if (alias) history.replaceState(history.state, '', alias);
    if (requested.section === 'develop' && requested.path !== '/setup') returnTo.current = requested.id;
  }, [alias, requested.path, requested.section, requested.id]);
  const prefs = useView('preferences', {}, requested.path);
  const shared = prefs.snapshot?.data;
  const profile = shared?.values;
  const theme = useTheme(!profile ? undefined : profile.theme === 'dark' || profile.theme === 'light' ? profile.theme : 'system');
  useLayoutEffect(() => {
    const root = document.documentElement;
    root.dataset.size = profile?.size === 90 ? 'small' : profile?.size === 110 ? 'large' : profile?.size === 125 ? 'extra' : 'normal';
    root.dataset.calm = String(!!profile?.reduceMotion);
  }, [profile]);
  const settings = requested.section === 'settings';
  const monitor = requested.section === 'monitor';
  const equipment = requested.path === '/manage/executors' || requested.path === '/manage/mcp';
  const permissions = requested.path === '/manage/skills';
  const knowledge = requested.section === 'manage';
  const route: Route = requested.id || monitor || knowledge || settings ? requested : { section: 'develop', path: '/', project: requested.project, title: t('nav.newSession') };
  const sidebar = useSidebar(route);
  const [toolbar, setToolbar] = useState<HTMLDivElement | null>(null);
  const [failed, fail] = useState(false);
  const { snapshot, error } = useView('projects', {});
  const projects = snapshot?.data ?? [];
  const available = projects.filter(p => p.id && p.available);
  const selected = available.find(p => p.id === requested.project) ?? available[0];
  const project = projects.find(p => p.sessions.some(s => s.id === route.id));
  const session = project?.sessions.find(s => s.id === route.id);
  async function changeTheme(value: Theme) {
    if (!shared || value === theme) return;
    const result = await backend.act({ type: 'configure', revision: shared.revision, values: { ...shared.values, theme: value } });
    fail(result.kind !== 'done');
  }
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
      {profile?.startup !== 'initial' && requested.scene === 'sandbox'
        ? <SandboxSetup key={requested.project} projects={available} prefs={shared} route={requested}
          enabled={id => drafts.enableEditing(id)}/>
        : <FirstRun projects={available} prefs={shared} initial={requested.project}/>}
    </div></div>;
  }
  if (settings) return <Shared projects={available} route={route} prefs={shared} error={prefs.error} returnTo={returnTo.current}/>;
  return <Defaults value={profile}><div className="app" data-screen={route.path} data-workspace={route.section === 'develop' || undefined}>
    <Sidebar projects={projects} route={route} theme={theme} forget={forget} {...sidebar}
      onThemeChange={shared && route.section === 'develop' ? changeTheme : undefined}/>
    <div className="main" inert={sidebar.drawer && !sidebar.collapsed}>
      <TitleBar live>
        {sidebar.collapsed && <IconButton data-expand-sidebar label={t('nav.expand')} icon="side" onClick={() => sidebar.collapse(false)}/>}
        {route.path === '/' && selected ? null : route.section === 'develop' ? <WorkspaceTitle heading={session?.name ?? route.title} live/> :
          <div className="crumbs" data-tauri-drag-region>
            <Icon name={knowledge ? 'boxes' : 'pulse'} size={16}/>{route.title}
          </div>}
        {session?.status === 'term' && <span className="chip small">{t('nav.terminal')}</span>}
        {session && <div className="session-tools" data-tauri-drag-region ref={setToolbar}/>}
        {route.section !== 'develop' && <a className="tool-btn small" href={href('/setup', selected?.id ? {project:selected.id} : {})}>{t('native.setup')}</a>}
        {route.section !== 'develop' && selected && <LanguageSelector compact/>}
      </TitleBar>
      {failed && <p role="alert">{t('common.failed')}</p>}
      {permissions ? <Permissions projects={available}/> :
        equipment ? <Equipment projects={available} servers={route.path === '/manage/mcp'}/> :
        knowledge ? <Knowledge projects={available} packs={route.path === '/manage/packs'}/> :
        route.path === '/monitor' ? <Overview revision={JSON.stringify(projects)}/> :
        route.path === '/monitor/compare' ? <Workers projects={available}/> :
        route.path === '/monitor/delivery' ? <Evidence projects={projects} initial={requested.project} error={error}/> :
        session ? <History key={session.id} id={session.id} toolbar={toolbar} readOnly={profile?.startup === 'readOnly'}/> :
        selected?.id ? <Home live drafts={drafts} filesOnly={profile?.startup === 'fileReview'} readOnly={profile?.startup === 'readOnly'} key={selected.id} project={selected.id} projects={available}/> :
        <main className="state-page" role="status" data-ready={snapshot || error ? true : undefined}>
          <Atom size={84}/>
          <h1 className="h2">{t(error ? 'nav.loadFailed' : !snapshot ? 'common.loading' : projects.length ? 'nav.projects' : 'nav.noProjects')}</h1>
          {snapshot && <a className="tool-btn" href={href('/setup')}>{t('setup.chooseFolder')}</a>}
          <LanguageSelector compact/>
        </main>}
    </div>
  </div></Defaults>;
}
