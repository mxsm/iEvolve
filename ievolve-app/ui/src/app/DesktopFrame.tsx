import { useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';
import { Icon, IconButton } from '../components/ui';
import { WorkspaceActions } from '../components/WorkspaceActions';
import type { Project } from '../domain/types';
import { useT } from '../i18n';
import { Shortcuts } from '../pages/settings/Shortcuts';
import { href, sections, type Route } from './routes';
import { History, initialFilters } from '../pages/library/History';
import { ProjectPicker, SessionSearch } from '../pages/library/Picker';
import { Sidebar, type PickerMode } from './Sidebar';
import { useSidebar } from './SidebarLayout';
import { TitleBar } from './TitleBar';
import '../pages/settings/navigation.css';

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

function moveFocus(event: KeyboardEvent<HTMLElement>) {
  if (event.altKey || event.ctrlKey || event.shiftKey || event.metaKey || event.nativeEvent.isComposing) return;
  const links = [...event.currentTarget.querySelectorAll('a')];
  const at = links.indexOf(event.target as HTMLAnchorElement);
  if (at < 0) return;
  const keys: Record<string, number> = {
    ArrowUp: at - 1, ArrowLeft: at - 1, ArrowDown: at + 1, ArrowRight: at + 1, Home: 0, End: links.length - 1,
  };
  const next = keys[event.key];
  if (next === undefined) return;
  event.preventDefault();
  links[(next + links.length) % links.length]?.focus();
}

const deviceTitles = {
  'nav.general': 'native.general', 'nav.model': 'native.heading', 'nav.project': 'native.projectAccess',
  'nav.appearance': 'native.appearance', 'nav.learning': 'native.learning', 'nav.data': 'native.data',
} as const;

function SectionNav({ route, project, previous, live }: { live: boolean; route: Route; project?: Project; previous?: string }) {
  const t = useT();
  const nav = useRef<HTMLElement>(null);
  const { section, path } = route;
  useLayoutEffect(() => {
    nav.current?.querySelector('[aria-current]')?.scrollIntoView?.({ block: 'nearest', inline: 'center' });
  }, [path]);
  const options: Record<string, string> = project?.id ? { project: project.id } : route.project ? { project: route.project } : {};
  const current = project?.sessions.find(s => s.id === previous);
  type Entry = (typeof sections)[keyof typeof sections][number];
  const label = (key: Entry[1]) => t(live && key in deviceTitles ? deviceTitles[key as keyof typeof deviceTitles] : key);
  const categories = [...sections.settings, ...sections.manage.slice(2)];
  function link([to, key, icon]: Entry) {
    return <a key={to} href={href(to, options)} aria-current={path === to ? 'page' : undefined}>
      <Icon name={icon} size={18}/>{label(key)}
    </a>;
  }
  const memory = path === '/manage/memory' || path === '/manage/packs';
  if (section === 'monitor' || memory) {
    return <nav className="section-tabs scroll" aria-label={t(memory ? 'nav.projectMemory' : 'nav.taskMonitor')}
      ref={nav} onKeyDown={moveFocus}>
      {(memory ? sections.manage.slice(0, 2) : sections.monitor).map(link)}
    </nav>;
  }
  return <nav className="pref-nav" aria-label={t('nav.settings')} ref={nav}>
    <h2>{t('nav.settings')}</h2>
    <label className="pref-jump">
      <Icon name="down" size={18}/>
      <select aria-label={t('nav.settings')} value={path} onChange={event => {
        const next = categories.find(([url]) => url === event.target.value);
        if (next) location.hash = href(next[0], options);
      }}>
        {categories.map(([url, key]) => <option key={url} value={url}>{label(key)}</option>)}
      </select>
    </label>
    <div className="pref-categories scroll" onKeyDown={moveFocus}>
      {sections.settings.map(link)}
      <h3>{t('nav.tools')}</h3>
      {sections.manage.slice(2).map(link)}
    </div>
    <a className="pref-back" href={current ? href(`/session/${current.id}`) : href('/', options)}>
      <Icon name="back" size={16}/><span>{t('nav.backToWorkspace')}</span>
    </a>
  </nav>;
}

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
  const heading = session?.name ?? (section === 'settings' ? t('nav.settings') : route.title);
  const preferences = section === 'settings' ||
    (section === 'manage' && path !== '/manage/memory' && path !== '/manage/packs');
  const live = !!forget;
  const content = path === '/history' ? <History projects={projects} filters={filters} onChange={setFilters} search={() => setPicker('search')}/> :
    path === '/settings/shortcuts' ? <Shortcuts/> : children;
  const navigation = !develop && <SectionNav live={live} route={route} project={project} previous={previous.current}/>;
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
      {preferences ? <div className="pref-window">
        {navigation}
        <div className="section-content">{content}</div>
      </div> : <>{navigation}{content}</>}
    </div>
    {picker === 'search' && <SessionSearch projects={projects} dismiss={dismiss} showAll={showAll}/>}
    {picker === 'projects' && <ProjectPicker projects={projects} current={project} live={live} dismiss={dismiss}/>}
  </div>;
}
