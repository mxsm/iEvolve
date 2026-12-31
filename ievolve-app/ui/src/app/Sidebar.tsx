import { memo, useEffect, useRef, useState } from 'react';
import { Icon, IconButton, Logo, Mark } from '../components/ui';
import type { Project, SessionSummary } from '../domain/types';
import { formatNumber, useT } from '../i18n';
import { href, type Route } from './routes';
import { SidebarLayout } from './SidebarLayout';
import { ProfileMenu } from './ProfileMenu';

const SessionLink = memo(function SessionLink({ item, current }: { item: SessionSummary; current: boolean }) {
  const t = useT();
  return <a className="side-row sm" aria-current={current ? 'page' : undefined}
    title={item.name} href={href(item.route ?? `/session/${item.id}`)}>
    <span className="side-status">{item.status === 'term'
      ? <span className="c-term"><Icon name="terminal" size={15}/><span className="sr">{t('nav.terminal')}</span></span>
      : item.status === 'idle' ? <><Mark kind="idle"/><span className="sr">{t('common.statusStopped')}</span></>
        : item.status === 'done' ? <span className="sr">{t('nav.completed')}</span> : <Mark size={15} label kind={item.status}/>}</span>
    <bdi className="clip grow">{item.name}</bdi>
    {item.when && <span className="count">{item.when}</span>}
  </a>;
});

type Forget = (id: string) => void;

function ProjectList({ project, route, current, forget }: { project: Project; route: Route; current: boolean; forget?: Forget }) {
  const t = useT();
  const [open, setOpen] = useState(current);
  useEffect(() => { if (current) setOpen(true); }, [current, route.id]);
  return <div className="project-tree">
    <div className="side-project">
      <button aria-expanded={open} onClick={() => setOpen(!open)}>
        <Icon name="right" size={14}/><Icon name="folder" size={18}/><bdi className="clip" title={project.name}>{project.name}</bdi>
      </button>
      {project.available !== false && <a className="icon-btn s" href={href('/', { project: project.id ?? project.name })}
        aria-label={t('nav.newSessionIn', { project: project.name })}><Icon name="compose" size={16}/></a>}
      {forget && project.id && <IconButton small icon="close" label={t('nav.forget', { project: project.name })}
        onClick={() => { if (project.id) forget(project.id); }}/>}
    </div>
    {open && (project.sessions.length
      ? project.sessions.map(item => <SessionLink key={item.id} item={item} current={item.id === route.id}/>)
      : <p className="mute small side-row">{t(project.available === false ? 'nav.unavailable' : 'nav.noSessions')}</p>)}
  </div>;
}

type Props = {
  projects: Project[];
  route: Route;
  collapsed: boolean;
  drawer: boolean;
  collapse: (value: boolean) => void;
  forget?: Forget;
};

// Attaching the session toolbar renders the shell again with the same navigation.
export const Sidebar = memo(function Sidebar({ projects, route, collapsed, collapse, drawer, forget }: Props) {
  const t = useT();
  const [search, setSearch] = useState(false);
  const searchButton = useRef<HTMLButtonElement>(null);
  function endSearch() {
    setSearch(false);
    searchButton.current?.focus();
  }
  const [query, setQuery] = useState('');
  const input = useRef<HTMLInputElement>(null);
  const sessions = projects.flatMap(p => p.sessions);
  const waiting = sessions.filter(s => s.status === 'ask').length;
  const { section, path } = route;
  const active = projects.find(p => route.id ? p.sessions.some(s => s.id === route.id)
    : route.project && (p.id ?? p.name) === route.project);
  const project = active ?? projects.find(p => p.available !== false);
  const projectKey = project?.id ?? project?.name;
  const options: Record<string, string> = projectKey && (forget || project !== projects[0] || route.project)
    ? { project: projectKey } : {};
  const newSession = forget && !projects.some(p => p.available) ? href('/setup') : href('/', options);
  const settings = href('/settings/general', options);
  const memory = path === '/manage/memory' || path === '/manage/packs';

  useEffect(() => {
    function shortcut(e: KeyboardEvent) {
      if (!e.ctrlKey || e.altKey || e.metaKey || e.shiftKey || e.isComposing || e.repeat || e.defaultPrevented || document.querySelector('dialog[open]')) return;
      if (e.key.toLowerCase() === 'k') {
        e.preventDefault();
        collapse(false);
        setSearch(true);
        input.current?.focus();
      } else if (e.key.toLowerCase() === 'n') {
        e.preventDefault();
        location.hash = newSession;
        if (drawer) collapse(true);
        setSearch(false);
      } else if (e.key === ',' || e.code === 'Comma') {
        e.preventDefault();
        location.hash = settings;
      }
    }
    window.addEventListener('keydown', shortcut);
    return () => window.removeEventListener('keydown', shortcut);
  }, [collapse, drawer, newSession, settings]);
  useEffect(() => { setSearch(false); setQuery(''); }, [path, route.project]);
  if (collapsed) return null;
  const matches = search ? sessions.filter(s => s.name.toLowerCase().includes(query.trim().toLowerCase())) : [];

  return <SidebarLayout drawer={drawer} close={() => collapse(true)} dismissSearch={search ? endSearch : undefined}>
    <div className="brand" data-tauri-drag-region>
      <Logo/><span className="grow" data-tauri-drag-region/>
      <IconButton icon="side" size={20} label={t('nav.collapse')} onClick={() => collapse(true)}/>
    </div>
    <div className="side-list scroll">
      <div className="side-tabs">
        <a className="side-row" href={newSession} aria-keyshortcuts="Control+N" aria-current={path === '/' ? 'page' : undefined}>
          <Icon name="compose" size={20}/><span className="grow">{t('nav.newSession')}</span>
        </a>
        <button ref={searchButton} className="side-row" aria-keyshortcuts="Control+K" onClick={() => { setSearch(true); input.current?.focus(); }}>
          <Icon name="search" size={20}/><span className="grow">{t('nav.search')}</span>
        </button>
        <a className="side-row" href={href('/monitor', options)} aria-current={section === 'monitor' || undefined}>
          <Icon name="pulse" size={20}/><span className="grow">{t('nav.taskMonitor')}</span>
          {waiting > 0 && <span className="badge" aria-label={t('nav.waiting', { count: waiting })}>{formatNumber(waiting)}</span>}
        </a>
        <a className="side-row" href={href('/manage/memory', options)} aria-current={memory || undefined}>
          <Icon name="book" size={19}/>{t('nav.projectMemory')}
        </a>
        <a className="side-row" href={href('/manage/executors', options)} aria-current={(section === 'manage' && !memory) || undefined}>
          <Icon name="boxes" size={20}/>{t('nav.tools')}
        </a>
      </div>
      {search ? <>
        <div className="side-box">
          <input className="grow" autoFocus ref={input} value={query} placeholder={t('nav.search')} aria-label={t('nav.keywords')}
            onChange={e => setQuery(e.target.value)}/>
          <IconButton small label={t('nav.closeSearch')} icon="close" onClick={endSearch}/>
        </div>
        {matches.map(item => <SessionLink key={item.id} item={item} current={item.id === route.id}/>)}
        {!matches.length && <p className="side-title">{t('nav.noMatches')}</p>}
      </> : <>
        <div className="side-title">
          <h2 className="grow">{t('nav.projects')}</h2>
          <a className="icon-btn s" href={href('/setup')} title={t('setup.chooseFolder')} aria-label={t('setup.chooseFolder')}>
            <Icon name="folderplus" size={18}/>
          </a>
        </div>
        {projects.map(p => <ProjectList key={p.id ?? p.name} project={p} current={project === p} route={route} forget={forget}/>)}
        <button className="side-row side-history" title={t('nav.sessions', { count: sessions.length })}
          onClick={() => { setQuery(''); setSearch(true); }}>
          <Icon name="clock" size={17}/>{t('nav.allSessions')}
        </button>
      </>}
    </div>
    <div className="side-foot">
      <ProfileMenu project={options.project} settings={settings}/>
      <a className="icon-btn" href={settings} title={t('nav.settings')} aria-label={t('nav.settings')}
        aria-keyshortcuts="Control+," aria-current={section === 'settings' || undefined}><Icon name="gear" size={19}/></a>
    </div>
  </SidebarLayout>;
});
