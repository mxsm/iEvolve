import { useLayoutEffect, useReducer, useState } from 'react';
import { createPortal } from 'react-dom';
import { useBackend, useView } from '../backend/context';
import { LanguageSelector } from '../components/LanguageSelector';
import { Atom, CheckBars, Icon, IconButton } from '../components/ui';
import { useT } from '../i18n';
import { Home } from '../pages/home/Home';
import { FirstRun } from '../pages/setup/FirstRun';
import { Knowledge } from '../pages/manage/Knowledge';
import { Equipment } from '../pages/manage/Equipment';
import { Permissions } from '../pages/manage/Permissions';
import { Overview } from '../pages/monitor/Overview';
import { Evidence } from '../pages/monitor/Evidence';
import { Workers } from '../pages/monitor/Workers';
import { Panel } from '../pages/panel/Panel';
import { Conversation } from '../pages/session/Conversation';
import { Sidebar } from './Sidebar';
import { TitleBar } from './TitleBar';
import { Defaults } from './shared';
import { Shared } from '../pages/settings/Shared';
import { href, useRoute, type Route } from './routes';
import { useTheme } from './theme';

function History({ id, toolbar }: { id: string; toolbar: HTMLElement | null }) {
  const t = useT();
  const [panel, open] = useState('');
  const { snapshot, error } = useView('session', { id });
  if (!snapshot) return <main className="state-page" role="status">{error ?? t('common.loading')}</main>;
  const session = snapshot.data;
  return <main className="with-aside" data-ready>
    {toolbar && session.tabs.length > 0 && createPortal(
      <>
        <span className="grow"/>
        {session.checks.total > 0 && <button className="tool-btn small" onClick={() => open('check')}>
          <CheckBars {...session.checks}/>{t('session.passed', session.checks)}
        </button>}
        <IconButton icon="panel" label={t('session.panel')} aria-pressed={!!panel}
          onClick={() => open(panel ? '' : session.tabs[0]!)}/>
      </>, toolbar)}
    <h1 className="sr">{snapshot.data.name}</h1>
    <Conversation session={session} readOnly={!session.canControl} sequence={snapshot.seq} onOpen={open}
      notice={!snapshot.data.items.length && <p className="mute">{t('nav.noReplies')}</p>}/>
    {panel && <Panel session={session} sequence={snapshot.seq} target={panel} onOpen={open} onClose={() => open('')}/>}
  </main>;
}

/** Keep unfinished pages out of both navigation and direct hash routes. */
export function RuntimeApp() {
  const backend = useBackend();
  const t = useT();
  const requested = useRoute();
  const [version, refresh] = useReducer(n => n + 1, 0);
  const prefs = useView('preferences', {}, requested.path + version);
  const shared = prefs.snapshot?.data;
  const profile = shared?.values;
  const theme = useTheme(profile?.theme === 'dark' || profile?.theme === 'light' ? profile.theme : 'system');
  useLayoutEffect(() => {
    const root = document.documentElement;
    root.dataset.size = profile?.size === 90 ? 'small' : profile?.size === 110 ? 'large' : profile?.size === 125 ? 'extra' : 'normal';
    root.dataset.calm = String(!!profile?.reduceMotion);
  }, [profile]);
  const settings = requested.section === 'settings';
  const monitor = requested.section === 'monitor';
  const equipment = requested.path === '/manage/executors' || requested.path === '/manage/mcp';
  const permissions = requested.path === '/manage/skills' || requested.path === '/manage/access';
  const knowledge = requested.section === 'manage';
  const route: Route = requested.id || monitor || knowledge || settings ? requested : { section: 'develop', path: '/', title: t('nav.projects') };
  const [collapsed, collapse] = useState(false);
  const [toolbar, setToolbar] = useState<HTMLDivElement | null>(null);
  const [failed, fail] = useState(false);
  const { snapshot, error } = useView('projects', {});
  const projects = snapshot?.data ?? [];
  const available = projects.filter(p => p.id && p.available);
  const selected = available.find(p => p.id === requested.project) ?? available[0];
  const project = projects.find(p => p.sessions.some(s => s.id === route.id));
  const session = project?.sessions.find(s => s.id === route.id);
  async function forget(id: string) {
    const result = await backend.act({ type: 'forgetProject', id });
    fail(result.kind !== 'done');
    if (result.kind === 'done' && project?.id === id) location.hash = href('/');
  }
  if (shared && (profile?.startup === 'initial' || requested.path === '/setup')) {
    return <div className="app"><div className="main">
      <TitleBar live/>
      <FirstRun projects={available} prefs={shared}/>
    </div></div>;
  }
  return <Defaults value={profile}><div className="app">
    {!collapsed && <Sidebar projects={projects} route={route} theme={theme} forget={forget} collapse={() => collapse(true)}/>}
    <div className="main">
      <TitleBar live>
        {collapsed && <IconButton label={t('nav.expand')} icon="side" onClick={() => collapse(false)}/>}
        <div className="crumbs" data-tauri-drag-region>
          <Icon name={settings ? 'settings' : knowledge ? 'boxes' : monitor ? 'pulse' : 'folder'} size={16}/>{monitor || knowledge || settings ? route.title : project?.name ?? t('nav.projects')}
          {session && <><span>/</span><span className="clip" aria-current="page">{session.name}</span></>}
        </div>
        {session?.status === 'term' && <span className="chip small">{t('nav.terminal')}</span>}
        {session && <div className="session-tools" data-tauri-drag-region ref={setToolbar}/>}
        {!session && <a className="tool-btn small" href={href('/setup')}>{t('common.startupChecks')}</a>}
        {!session && selected && <LanguageSelector compact/>}
      </TitleBar>
      {failed && <p role="alert">{t('common.failed')}</p>}
      {settings ? <Shared key={route.path} projects={available} route={route} prefs={shared} error={prefs.error} refresh={refresh}/> :
        permissions ? <Permissions projects={available} skills={route.path === '/manage/skills'}/> :
        equipment ? <Equipment projects={available} servers={route.path === '/manage/mcp'}/> :
        knowledge ? <Knowledge projects={available} packs={route.path === '/manage/packs'}/> :
        route.path === '/monitor' ? <Overview revision={JSON.stringify(projects)}/> :
        route.path === '/monitor/compare' ? <Workers projects={available}/> :
        route.path === '/monitor/delivery' ? <Evidence projects={projects} initial={requested.project} error={error}/> :
        session ? <History key={session.id} id={session.id} toolbar={toolbar}/> :
        selected?.id ? <Home live readOnly={profile?.startup === 'readOnly'} key={selected.id + (shared?.revision ?? '')} project={selected.id} projects={available}/> :
        <main className="state-page" role="status" data-ready={snapshot || error ? true : undefined}>
          <Atom size={84}/>
          <h1 className="h2">{t(error ? 'nav.loadFailed' : !snapshot ? 'common.loading' : projects.length ? 'nav.projects' : 'nav.noProjects')}</h1>
          {snapshot && <a className="tool-btn" href={href('/setup')}>{t('setup.chooseFolder')}</a>}
          <LanguageSelector compact/>
        </main>}
    </div>
  </div></Defaults>;
}
