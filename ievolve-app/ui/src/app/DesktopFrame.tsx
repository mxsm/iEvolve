import { lazy, Suspense, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { WindowMenu } from './WindowMenu';
import { ChatOptions, useChatOptions } from './ChatActions';
import { WindowZoom } from './Zoom';
import { ThreadDrafts, TurnSlot } from '../pages/session/Conversation';
import type { ComposerContents } from '../pages/home/Context';
import { Icon, IconButton } from '../components/ui';
import { BrowserDock, useBrowserDock } from './BrowserDock';
import { WorkspaceActions } from '../components/WorkspaceActions';
import type { Project } from '../domain/types';
import { useT } from '../i18n';
import { ProfilePage } from '../pages/settings/ProfileSettings';
import { useWindowAppearance } from '../pages/settings/ThemeEditor';
import { Shortcuts } from '../pages/settings/Shortcuts';
import { href, isDestination, isKnowledge, type Route } from './routes';
import { Destinations } from './Destinations';
import { MonitorFrame } from '../pages/monitor/MonitorFrame';
import { History, initialFilters } from '../pages/library/History';
import { ProjectPicker, SessionSearch } from '../pages/library/Picker';
import { Sidebar, type PickerMode } from './Sidebar';
import { useSidebar } from './SidebarLayout';
import { TitleBar } from './TitleBar';
import { SectionNav } from './SectionNav';
import '../styles/desktop.css';

const SideBrowser = lazy(() => import('./SideBrowser'));

type Props = {
  route: Route;
  projects: Project[];
  project?: Project;
  readOnly?: boolean;
  forget?: (id: string) => void;
  toolbar: (element: HTMLDivElement | null) => void;
  actions?: ReactNode;
  notice?: ReactNode;
  children: ReactNode;
};

/** Keep the project list and window controls mounted when navigating between sections. */
export function DesktopFrame({ route, projects: source, project, toolbar, readOnly, forget, actions, notice, children }: Props) {
  const t = useT();
  const aliases = useChatOptions();
  const projects = aliases.size ? source.map(p => ({...p,sessions:p.sessions.map(row => {
    const name = aliases.get(row.id)?.alias;
    return name ? {...row,name} : row;
  })})) : source;
  const sidebar = useSidebar(route);
  const appearance = useWindowAppearance();
  const [drafts] = useState(() => new Map<string,ComposerContents>());
  const [turnSlot, setTurnSlot] = useState<HTMLDivElement | null>(null);
  const [picker, setPicker] = useState<PickerMode>();
  const [filters, setFilters] = useState(initialFilters);
  function dismiss() { setPicker(undefined); }
  function showAll(query: string) {
    setFilters({ ...initialFilters, query });
    dismiss();
    location.hash = href('/history', project?.id ? { project: project.id } : route.project ? { project: route.project } : {});
  }
  const { path, section, id } = route;
  const session = project?.sessions.find(s => s.id === id);
  const previous = useRef<string | undefined>(undefined);
  useLayoutEffect(() => {
    if (section === 'develop' && (id || path === '/')) previous.current = id;
    dismiss();
  }, [section, path, id, route.project]);
  const develop = section === 'develop';
  const browser = useBrowserDock(develop, JSON.stringify([path,id,project?.id]));
  const heading = (id && aliases.get(id)?.alias) ?? session?.name ?? (path === '/' && !readOnly && project ? t('nav.newChat') : section === 'settings' ? t('nav.settings') :
    section === 'manage' && !isKnowledge(path) ? t('nav.tools') : route.title);
  const preferences = section === 'settings' ||
    (section === 'manage' && !isKnowledge(path));
  const live = !!forget;
  const content = isDestination(path) ? <Destinations key={path} path={path} projects={projects} project={project} onProjects={() => setPicker('projects')}/> :
    path === '/history' ? <History projects={projects} filters={filters} onChange={setFilters} search={() => setPicker('search')}/> :
    path === '/settings/shortcuts' ? <Shortcuts project={project?.id ?? route.project}/> :
    path === '/settings/profile' ? <ProfilePage projects={projects}/> : children;
  const navigation = !develop && !(live && isKnowledge(path)) && <SectionNav route={route} project={project} previous={previous.current}/>;
  return <div className="app" data-screen={path} data-workspace={develop || undefined} {...appearance}>
    <WindowZoom/>
    <TitleBar live={live}>
      <WindowMenu project={project?.id ?? route.project} setup={live && !projects.some(p => p.available)}
        collapsed={sidebar.collapsed} collapse={sidebar.collapse} openPicker={setPicker}/>
    </TitleBar>
    <ChatOptions.Provider value={aliases}>
    <BrowserDock value={browser}>
    <div className="desktop-body" data-preferences={preferences || undefined}>
      <Sidebar turnSlot={setTurnSlot} openPicker={setPicker} projects={projects} route={route} forget={forget} {...sidebar}/>
    <div className="main" inert={sidebar.drawer && !sidebar.collapsed}>
      <header className="workspace-header" data-tauri-drag-region>
        <div className="crumbs workspace-title" data-tauri-drag-region data-chat={!!session || undefined}>
          <bdi className="clip" data-tauri-drag-region aria-current="page" title={heading}>{heading}</bdi>
          {id && <WorkspaceActions live={live} readOnly={readOnly} project={project?.id}/>}
          {project && <span className="workspace-project" data-tauri-drag-region>
            <button className="project-chooser" aria-haspopup="dialog" aria-label={t('nav.projectDialog') + ' ' + project.name}
              onClick={() => setPicker('projects')}>
              <Icon name="folder" size={17}/><bdi className="clip" title={project.name}>{project.name}</bdi>
            </button>
          </span>}
        </div>
        {session?.status === 'term' && <span className="chip small">{t('nav.terminal')}</span>}
        {browser && <IconButton data-browser-toggle icon="globe" size={16}
          label={t('nav.browserOpen')} aria-pressed={browser.open} aria-keyshortcuts="Control+t" onClick={browser.show}/>}
        {id && <div className="session-tools" data-tauri-drag-region ref={toolbar}/>}
        {actions}
      </header>
      {notice}
      {section === 'monitor'
        ? <MonitorFrame route={route} navigation={navigation} project={project?.id}>{content}</MonitorFrame>
        : preferences ? <div className="pref-window">
        {navigation}
        <div className="section-content">{content}</div>
      </div> : <TurnSlot value={turnSlot}><ThreadDrafts value={drafts}>{navigation}{content}</ThreadDrafts></TurnSlot>}
    </div>
    {browser?.open && <Suspense fallback={null}><SideBrowser close={browser.close}/></Suspense>}
    </div>
    </BrowserDock>
    </ChatOptions.Provider>
    {(picker === 'search' || picker === 'commands') && <SessionSearch projects={projects} dismiss={dismiss} showAll={showAll}
      commands={picker === 'commands'} project={project?.id ?? route.project}/>}
    {picker === 'projects' && <ProjectPicker projects={projects} current={project} live={live} dismiss={dismiss}/>}
  </div>;
}
