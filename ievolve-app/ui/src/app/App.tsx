import { lazy, Suspense, useEffect, useState } from 'react';
import { useView } from '../backend/context';
import { Atom, Button, Icon, IconButton } from '../components/ui';
import { href, titles, useRoute } from './routes';
import { SessionPage } from './SessionPage';
import { Home } from '../pages/home/Home';
import { Sidebar } from './Sidebar';
import { TitleBar } from './TitleBar';
import { useTheme } from './theme';
import { ErrorCard } from '../components/ErrorCard';
import { usePreferences } from './preferences';
const Setup = lazy(() => import('../pages/setup/Setup').then(m => ({ default: m.Setup })));
const Settings = lazy(() => import('../pages/settings/Settings').then(m => ({ default: m.Settings })));
const Overview = lazy(() => import('../pages/monitor/Overview').then(m => ({ default: m.Overview })));
const Compare = lazy(() => import('../pages/monitor/Compare').then(m => ({ default: m.Compare })));
const Delivery = lazy(() => import('../pages/monitor/Delivery').then(m => ({ default: m.Delivery })));
const management = {
  '/manage/memory': lazy(() => import('../pages/manage/Memory').then(m => ({ default: m.Memory }))),
  '/manage/packs': lazy(() => import('../pages/manage/Packs').then(m => ({ default: m.Packs }))),
  '/manage/executors': lazy(() => import('../pages/manage/Executors').then(m => ({ default: m.Executors }))),
  '/manage/mcp': lazy(() => import('../pages/manage/Mcp').then(m => ({ default: m.Mcp }))),
  '/manage/skills': lazy(() => import('../pages/manage/Skills').then(m => ({ default: m.Skills }))),
  '/manage/access': lazy(() => import('../pages/manage/Access').then(m => ({ default: m.Access }))),
};
const States = import.meta.env.DEV ? lazy(() => import('./States')) : null;

export function App() {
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

  if (route.path === '/setup') return <div className="main setup-window">
    <TitleBar/>
    <Suspense fallback={<main className="state-page">正在加载…</main>}><Setup scene={route.scene}/></Suspense>
  </div>;
  return <div className="app">
    {!collapsed && <Sidebar readOnly={readOnly} projects={projects} route={route} theme={theme} collapse={() => collapse(true)}/>}
    <div className="main">
      <TitleBar>
        {collapsed && <IconButton label="展开侧栏" icon="side" onClick={() => collapse(false)}/>}
        <div className="crumbs" data-tauri-drag-region>
          {route.section === 'develop' && project ? <><Icon name="folder" size={16}/>{project.name}</> : titles[route.section]}
          <span data-tauri-drag-region>/</span><span className="clip" data-tauri-drag-region aria-current="page">{heading}</span>
        </div>
        {route.id && <div className="session-tools" data-tauri-drag-region ref={setToolbar}/>}
        {readOnly && <a className="chip small c-sun" href={href('/setup')}>只读模式</a>}
      </TitleBar>
      {route.scene === 'terminal' && <ErrorCard id="terminal" compact/>}
      {route.scene === 'disk' && <ErrorCard id="disk" compact/>}
      {States && route.path === '/dev/states' ? <Suspense fallback="正在加载…"><States/></Suspense> :
        error || !projects.length ? <main className="state-page" role="status">
          <Atom size={84}/>
          <h1 className="h2">{error || (snapshot ? '还没有项目' : '正在加载…')}</h1>
          {(error || snapshot) && <Button onClick={() => { location.hash = href(route.path); }}>{error ? '重试' : '返回示例'}</Button>}
        </main> :
        route.path === '/' && project ? <Home readOnly={readOnly} key={route.scene} project={project.name} projects={projects} scene={route.scene}/> :
        Management ? <Suspense fallback={<main className="state-page">正在加载…</main>}><Management scene={route.scene}/></Suspense> :
        route.section === 'monitor' ? <Suspense fallback={<main className="state-page">正在加载…</main>}>
          {route.path === '/monitor' ? <Overview/> : route.path === '/monitor/compare' ? <Compare/> : <Delivery notice={route.scene === 'conflict' && <ErrorCard id="conflict"/>}/>}
        </Suspense> :
        route.id ? <SessionPage key={route.id} id={route.id} scene={route.scene} toolbar={toolbar}/> :
        <Suspense fallback={<main className="state-page">正在加载…</main>}>
          <Settings tab={route.path.split('/')[2] ?? 'general'} errorCard={route.scene === 'signature' && <ErrorCard id="signature"/>}/>
        </Suspense>}
    </div>
  </div>;
}
