import { lazy, Suspense, useEffect, useState } from 'react';
import { useView } from '../backend/context';
import { useT } from '../i18n';
import { Atom, Button, Icon, IconButton } from '../components/ui';
import { href, titles, useRoute } from './routes';
import { SessionPage } from './SessionPage';
import { Home } from '../pages/home/Home';
import { Sidebar } from './Sidebar';
import { TitleBar } from './TitleBar';
import { useTheme } from './theme';
import { ErrorCard } from '../components/ErrorCard';
import { usePreferences } from './preferences';
import { Setup } from '../pages/setup/Setup';
import { Settings } from '../pages/settings/Settings';
import { Overview } from '../pages/monitor/Overview';
import { Compare } from '../pages/monitor/Compare';
import { Delivery } from '../pages/monitor/Delivery';
import { Memory } from '../pages/manage/Memory';
import { Packs } from '../pages/manage/Packs';
import { Executors } from '../pages/manage/Executors';
import { Mcp } from '../pages/manage/Mcp';
import { Skills } from '../pages/manage/Skills';
import { Access } from '../pages/manage/Access';

// Keep local pages ready for the first navigation without a Suspense fallback.
const management = {
  '/manage/memory': Memory,
  '/manage/packs': Packs,
  '/manage/executors': Executors,
  '/manage/mcp': Mcp,
  '/manage/skills': Skills,
  '/manage/access': Access,
};
const States = import.meta.env.DEV ? lazy(() => import('./States')) : null;

export function App() {
  const t = useT();
  const route = useRoute();
  const theme = useTheme();
  usePreferences();
  const readOnly = useView('setup', {}).snapshot?.data.readOnly;
  const [toolbar, setToolbar] = useState<HTMLDivElement | null>(null);
  const [collapsed, collapse] = useState(false);
  const Management = route.section === 'manage' ? management[route.path as keyof typeof management] : undefined;
  const { snapshot, error } = useView('projects', { scene: Management && route.scene === 'empty' ? undefined : route.scene });
  const projects = snapshot?.data ?? [];
  const project = projects.find(p => route.id ? p.sessions.some(s => s.id === route.id) : p.name === route.project) ?? projects[0];
  const session = project?.sessions.find(s => s.id === route.id);
  const heading = session?.name ?? route.title;
  useEffect(() => {
    function shortcut(e: KeyboardEvent) {
      if (!e.ctrlKey || e.isComposing || e.key.toLowerCase() !== 'n') return;
      e.preventDefault();
      location.hash = href('/');
    }
    window.addEventListener('keydown', shortcut);
    return () => window.removeEventListener('keydown', shortcut);
  }, []);

  if (States && route.path === '/dev/states' && route.scene === 'errors') {
    return <Suspense fallback={t('common.loading')}><States errorsOnly/></Suspense>;
  }
  if (route.path === '/setup') return <div className="main setup-window">
    <TitleBar/>
    <Setup scene={route.scene}/>
  </div>;
  return <div className="app">
    {!collapsed && <Sidebar readOnly={readOnly} projects={projects} route={route} theme={theme} collapse={() => collapse(true)}/>}
    <div className="main">
      <TitleBar>
        {collapsed && <IconButton label={t('nav.expand')} icon="side" onClick={() => collapse(false)}/>}
        <div className="crumbs" data-tauri-drag-region>
          {route.section === 'develop' && project ? <><Icon name="folder" size={16}/>{project.name}</> : t(titles[route.section])}
          <span data-tauri-drag-region>/</span><span className="clip" data-tauri-drag-region aria-current="page">{heading}</span>
        </div>
        {route.id && <div className="session-tools" data-tauri-drag-region ref={setToolbar}/>}
        {readOnly && <a className="chip small c-sun" href={href('/setup')}>{t('nav.readOnly')}</a>}
      </TitleBar>
      {route.scene === 'terminal' && <ErrorCard id="terminal" compact/>}
      {route.scene === 'disk' && <ErrorCard id="disk" compact/>}
      {States && route.path === '/dev/states' ? <Suspense fallback={t('common.loading')}><States/></Suspense> :
        error || !projects.length ? <main className="state-page" role="status">
          <Atom size={84}/>
          <h1 className="h2">{t(error ? 'nav.loadFailed' : snapshot ? 'nav.noProjects' : 'common.loading')}</h1>
          {(error || snapshot) && <Button onClick={() => { location.hash = href(route.path); }}>{t(error ? 'nav.retry' : 'nav.backToSample')}</Button>}
        </main> :
        route.path === '/' && project ? <Home readOnly={readOnly} key={route.scene} project={project.name} projects={projects} scene={route.scene}/> :
        Management ? <Management scene={route.scene}/> :
        route.path === '/monitor' ? <Overview/> :
        route.path === '/monitor/compare' ? <Compare/> :
        route.path === '/monitor/delivery' ? <Delivery notice={route.scene === 'conflict' && <ErrorCard id="conflict"/>}/> :
        route.id ? <SessionPage key={route.id} id={route.id} scene={route.scene} toolbar={toolbar}/> :
        <Settings tab={route.path.split('/')[2] ?? 'general'} errorCard={route.scene === 'signature' && <ErrorCard id="signature"/>}/>}
    </div>
  </div>;
}
