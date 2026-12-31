import { useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { Icon, IconButton } from '../components/ui';
import { WorkspaceActions } from '../components/WorkspaceActions';
import type { Project } from '../domain/types';
import { useT } from '../i18n';
import { ProfileSettings } from '../pages/settings/ProfileSettings';
import { Shortcuts } from '../pages/settings/Shortcuts';
import { href, isKnowledge, type Route } from './routes';
import { MonitorFrame } from '../pages/monitor/MonitorFrame';
import { History, initialFilters } from '../pages/library/History';
import { ProjectPicker, SessionSearch } from '../pages/library/Picker';
import { Sidebar, type PickerMode } from './Sidebar';
import { useSidebar } from './SidebarLayout';
import { TitleBar } from './TitleBar';
import { SectionNav } from './SectionNav';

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
export function DesktopFrame({ route, projects, project, toolbar, readOnly, forget, actions, notice, children }: Props) {
  const t = useT();
  const sidebar = useSidebar(route);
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
    if (section === 'develop' && path !== '/history') previous.current = id;
    dismiss();
  }, [section, path, id, route.project]);
  const develop = section === 'develop';
  const heading = session?.name ?? (section === 'settings' ? t('nav.settings') :
    section === 'manage' && !isKnowledge(path) ? t('nav.tools') : route.title);
  const preferences = section === 'settings' ||
    (section === 'manage' && !isKnowledge(path));
  const live = !!forget;
  const content = path === '/history' ? <History projects={projects} filters={filters} onChange={setFilters} search={() => setPicker('search')}/> :
    path === '/settings/shortcuts' ? <Shortcuts project={project?.id ?? route.project}/> :
    path === '/settings/profile' ? <ProfileSettings/> : children;
  const navigation = !develop && !(live && isKnowledge(path)) && <SectionNav route={route} project={project} previous={previous.current}/>;
  return <div className="app" data-screen={path} data-workspace={develop || undefined}>
    <Sidebar openPicker={setPicker} projects={projects} route={route} forget={forget} {...sidebar}/>
    <div className="main" inert={sidebar.drawer && !sidebar.collapsed}>
      <TitleBar live={live}>
        {sidebar.collapsed && <IconButton data-expand-sidebar label={t('nav.expand')} icon="side" onClick={() => sidebar.collapse(false)}/>}
        <div className="crumbs workspace-title" data-tauri-drag-region>
          {project && <span className="workspace-project" data-tauri-drag-region>
            <button className="project-chooser" aria-haspopup="dialog" aria-label={t('nav.projectDialog') + ' ' + project.name}
              onClick={() => setPicker('projects')}>
              <Icon name="folder" size={19}/><bdi className="clip" title={project.name}>{project.name}</bdi>
            </button>
            <Icon name="right" size={14}/>
          </span>}
          <bdi className="clip" data-tauri-drag-region aria-current="page" title={heading}>{heading}</bdi>
          {id && <WorkspaceActions live={live} readOnly={readOnly} project={project?.id}/>}
        </div>
        {session?.status === 'term' && <span className="chip small">{t('nav.terminal')}</span>}
        {id && <div className="session-tools" data-tauri-drag-region ref={toolbar}/>}
        {actions}
      </TitleBar>
      {notice}
      {section === 'monitor'
        ? <MonitorFrame route={route} navigation={navigation} project={project?.id}>{content}</MonitorFrame>
        : preferences ? <div className="pref-window">
        {navigation}
        <div className="section-content">{content}</div>
      </div> : <>{navigation}{content}</>}
    </div>
    {picker === 'search' && <SessionSearch projects={projects} dismiss={dismiss} showAll={showAll}/>}
    {picker === 'projects' && <ProjectPicker projects={projects} current={project} live={live} dismiss={dismiss}/>}
  </div>;
}
