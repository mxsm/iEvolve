import { memo, useEffect, useRef, useState } from 'react';
import { ChoiceMenu, Icon, IconButton, Logo, Mark, Menu } from '../components/ui';
import type { Project, SessionSummary } from '../domain/types';
import { formatNumber, useT } from '../i18n';
import { href, sections, titles, type Route } from './routes';
import { SidebarLayout } from './SidebarLayout';
import { ProfileMenu } from './ProfileMenu';
import { setTheme, themes, type Theme } from './theme';

const SessionLink = memo(function SessionLink({ item, current }: { item: SessionSummary; current: boolean }) {
  const t = useT();
  return <a className="side-row sm" aria-current={current ? 'page' : undefined}
    title={item.name} href={href(item.route ?? `/session/${item.id}`)}>
    <span className="clip grow">{item.name}</span>
    {item.when && <span className="count">{item.when}</span>}
    {item.status === 'term'
      ? <span className="c-term"><Icon name="terminal" size={15}/><span className="sr">{t('nav.terminal')}</span></span>
      : item.status === 'idle' ? <><Mark kind="idle"/><span className="sr">{t('common.statusStopped')}</span></>
        : item.status === 'done' ? <span className="sr">{t('nav.completed')}</span> : <Mark size={15} label kind={item.status}/>}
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
        <Icon name="folder" size={17}/><span className="clip" title={project.name}>{project.name}</span><Icon name="right" size={14}/>
      </button>
      {project.available !== false && <a className="icon-btn s" href={href('/', { project: project.id ?? project.name })}
        aria-label={t('nav.newSessionIn', { project: project.name })}><Icon name="plus"/></a>}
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
  theme: Theme;
  collapsed: boolean;
  drawer: boolean;
  collapse: (value: boolean) => void;
  forget?: Forget;
  onThemeChange?: (value: Theme) => void;
};

// Attaching the session toolbar renders the shell again with the same navigation.
export const Sidebar = memo(function Sidebar({ projects, route, theme, collapsed, collapse, drawer, forget, onThemeChange }: Props) {
  const t = useT();
  const [manage, setManage] = useState(false);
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
  const newSession = forget && !projects.some(p => p.available) ? href('/setup') : href('/');
  const memory = href('/manage/memory', project?.id ? { project: project.id } : {});
  const profileProject = forget ? project?.id : undefined;
  const settings = href('/settings/general', profileProject ? { project: profileProject } : {});

  useEffect(() => {
    function shortcut(e: KeyboardEvent) {
      if (!e.ctrlKey || e.altKey || e.shiftKey || e.isComposing || document.querySelector('dialog[open]')) return;
      if (e.key.toLowerCase() === 'k') {
        e.preventDefault();
        collapse(false);
        setSearch(true);
        input.current?.focus();
      } else if (e.key.toLowerCase() === 'n') {
        e.preventDefault();
        location.hash = newSession;
        setSearch(false);
      } else if (e.key === ',' || e.code === 'Comma') {
        e.preventDefault();
        location.hash = settings;
      }
    }
    window.addEventListener('keydown', shortcut);
    return () => window.removeEventListener('keydown', shortcut);
  }, [collapse, newSession, settings]);
  useEffect(() => { setSearch(false); setQuery(''); setManage(false); }, [path]);
  if (collapsed) return null;
  const matches = search ? sessions.filter(s => s.name.toLowerCase().includes(query.trim().toLowerCase())) : [];

  return <SidebarLayout drawer={drawer} close={() => collapse(true)} dismissSearch={search ? endSearch : undefined}>
    <div className="brand" data-tauri-drag-region>
      <Logo/><span className="grow" data-tauri-drag-region/>
      <IconButton icon="side" size={20} label={t('nav.collapse')} onClick={() => collapse(true)}/>
    </div>
    <div className="side-list scroll">
      <div className="side-tabs">
        <a className="side-row" href={newSession} aria-current={path === '/' ? 'page' : undefined}>
          <Icon name="compose" size={20}/><span className="grow">{t('nav.newSession')}</span><span className="count">Ctrl N</span>
        </a>
        <button ref={searchButton} className="side-row" onClick={() => { setSearch(true); input.current?.focus(); }}>
          <Icon name="search" size={20}/><span className="grow">{t('nav.search')}</span><span className="count">Ctrl K</span>
        </button>
        <a className="side-row" href={href('/monitor')} aria-current={section === 'monitor' || undefined}>
          <Icon name="pulse" size={20}/><span className="grow">{t('nav.taskMonitor')}</span>
          {waiting > 0 && <span className="badge" aria-label={t('nav.waiting', { count: waiting })}>{formatNumber(waiting)}</span>}
        </a>
        <a className="side-row" href={memory} aria-current={path === '/manage/memory' || undefined}>
          <Icon name="stack" size={20}/>{t('nav.projectMemory')}
        </a>
        {section === 'develop' ? <>
          <button className="side-row" aria-expanded={manage} onClick={() => setManage(!manage)}>
            <Icon name="grid" size={20}/><span className="grow">{t('nav.manage')}</span>
            <Icon name={manage ? 'down' : 'right'} size={14}/>
          </button>
          {manage && <div className="side-manage">
            {sections.manage.map(([to, text, icon]) =>
              <a className="side-row" key={to} href={href(to, project?.id ? { project: project.id } : {})}><Icon name={icon}/>{t(text)}</a>)}
          </div>}
        </> : <a className="side-row" href={memory} aria-current={(section === 'manage' && path !== '/manage/memory') || undefined}>
          <Icon name="grid" size={20}/><span className="grow">{t('nav.manage')}</span><Icon name="right" size={14}/>
        </a>}
      </div>
      {search ? <>
        <div className="side-box">
          <input className="grow" autoFocus ref={input} value={query} placeholder={t('nav.search')} aria-label={t('nav.keywords')}
            onChange={e => setQuery(e.target.value)}/>
          <IconButton small label={t('nav.closeSearch')} icon="close" onClick={endSearch}/>
        </div>
        {matches.map(item => <SessionLink key={item.id} item={item} current={item.id === route.id}/>)}
        {!matches.length && <p className="side-title">{t('nav.noMatches')}</p>}
      </> : section === 'develop' ? <>
        <div className="side-title">
          <h2 className="grow">{t('nav.projects')}</h2>
          <Menu className="icon-btn s" label={t('nav.projectActions')} placement="down" align="right"
            trigger={<Icon name="more" size={17} width={3}/>}>
            {close => <>
              <button role="menuitem" onClick={() => { close(); setSearch(true); }}>
                <Icon name="clock" size={16}/>{t('nav.sessions', { count: sessions.length })}
              </button>
              <a role="menuitem" href={href('/setup')} onClick={close}><Icon name="folderplus" size={16}/>{t('setup.chooseFolder')}</a>
            </>}
          </Menu>
        </div>
        {projects.map(p => <ProjectList key={p.id ?? p.name} project={p} current={project === p} route={route} forget={forget}/>)}
      </> : <>
        <h2 className="side-title">{t(titles[section])}</h2>
        {sections[section].map(([to, text, icon]) => <a className="side-row" key={to}
          href={href(to, forget && route.project ? {project:route.project} : {})}
          aria-current={path === to ? 'page' : undefined}><Icon name={icon}/>{t(text)}</a>)}
        {section === 'monitor' && !forget && <div className="monitor-counts">
          <h2 className="side-title">{t('nav.status')}</h2>
          {([['ask', 'common.statusAsk'], ['now', 'common.statusNow'], ['bad', 'nav.bad'], ['done', 'nav.done']] as const).map(([key, title]) =>
            <div className="side-row small" key={key}>
              <Mark kind={key === 'done' ? 'ok' : key}/><span className="grow">{t(title)}</span>
              <span className={key === 'ask' && waiting ? 'badge' : 'count'}>{formatNumber(sessions.filter(item => item.status === key).length)}</span>
            </div>)}
        </div>}
      </>}
    </div>
    <div className="side-foot">
      <ProfileMenu project={profileProject} settings={settings}/>
      <a className="icon-btn" href={settings} title={t('nav.settings')} aria-label={t('nav.settings')}
        aria-keyshortcuts="Control+," aria-current={section === 'settings' || undefined}><Icon name="gear" size={19}/></a>
      {forget && !onThemeChange ? <a className="icon-btn" aria-label={t('nav.switchTheme')} href={href('/settings/appearance', project?.id ? {project:project.id} : {})}><Icon name={theme === 'light' ? 'moon' : 'sun'}/></a> :
        <ChoiceMenu className="icon-btn" align="right" label={t('nav.switchTheme')} value={theme} options={themes.map(({ key, name }) => ({ key, name: t(name) }))}
          onChange={onThemeChange ?? setTheme} showValue={<span className="theme-symbol"><Icon name="moon"/><Icon name="sun"/></span>}/>}
    </div>
  </SidebarLayout>;
});
