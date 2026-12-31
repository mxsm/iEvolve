import { memo, useEffect, useState } from 'react';
import { Icon, IconButton, Logo, Mark } from '../components/ui';
import type { Project, SessionSummary } from '../domain/types';
import { formatNumber, useT } from '../i18n';
import { isKnowledge, href, type Route } from './routes';
import { activity, useMinute } from '../pages/library/catalog';
import { SidebarLayout } from './SidebarLayout';
import { ProfileMenu } from './ProfileMenu';
import { canNavigate, chordOf, useBindings } from './shortcuts';

const SessionLink = memo(function SessionLink({ item, current, now }: { item: SessionSummary; current: boolean; now: number }) {
  const t = useT();
  return <a className="side-row sm" aria-current={current ? 'page' : undefined}
    title={item.name} href={href(item.route ?? `/session/${item.id}`)}>
    <span className="side-status">{item.status === 'term'
      ? <span className="c-term"><Icon name="terminal" size={15}/><span className="sr">{t('nav.terminal')}</span></span>
      : item.status === 'idle' ? <><Mark kind="idle"/><span className="sr">{t('common.statusStopped')}</span></>
        : item.status === 'done' ? <span className="sr">{t('nav.completed')}</span> : <Mark size={15} label kind={item.status}/>}</span>
    <bdi className="clip grow">{item.name}</bdi>
    {item.when && <span className="count" title={item.when}>{activity(item.when, now)}</span>}
  </a>;
});

type Forget = (id: string) => void;

function ProjectList({ project, route, current, forget, now }: { now: number; project: Project; route: Route; current: boolean; forget?: Forget }) {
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
      ? project.sessions.map(item => <SessionLink key={item.id} item={item} now={now} current={item.id === route.id}/>)
      : <p className="mute small side-row">{t(project.available === false ? 'nav.unavailable' : 'nav.noSessions')}</p>)}
  </div>;
}

export type PickerMode = 'search' | 'projects';

type Props = {
  projects: Project[];
  route: Route;
  collapsed: boolean;
  drawer: boolean;
  collapse: (value: boolean) => void;
  forget?: Forget;
  openPicker: (mode: PickerMode) => void;
};

// Attaching the session toolbar renders the shell again with the same navigation.
export const Sidebar = memo(function Sidebar({ projects, route, collapsed, collapse, drawer, forget, openPicker }: Props) {
  const t = useT();
  const now = useMinute();
  const bindings = useBindings();
  const sessions = projects.flatMap(p => p.sessions);
  const waiting = sessions.filter(s => s.status === 'ask').length;
  const { section, path } = route;
  const active = projects.find(p => route.id ? p.sessions.some(s => s.id === route.id)
    : route.project && (p.id ?? p.name) === route.project);
  const project = active ?? projects.find(p => p.available !== false);
  const projectKey = project?.id ?? project?.name;
  const options: Record<string, string> = projectKey && (forget || project !== projects[0] || route.project)
    ? { project: projectKey } : {};
  const welcome = !!forget && projects.length === 0 && path === '/';
  const newSession = forget && !projects.some(p => p.available) ? href('/setup') : href('/', options);
  const settings = href('/settings/general', options);
  const shortcuts = href('/settings/shortcuts', options);
  const memory = isKnowledge(path);

  useEffect(() => {
    function shortcut(e: KeyboardEvent) {
      if (!canNavigate(e)) return;
      const chord = chordOf(e);
      if (e.key === 'F1' && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
        e.preventDefault();
        location.hash = shortcuts;
      } else if (chord === bindings.search) {
        e.preventDefault();
        openPicker('search');
      } else if (chord === bindings.newSession || chord === bindings.settings) {
        e.preventDefault();
        location.hash = chord === bindings.newSession ? newSession : settings;
        if (drawer) collapse(true);
      } else if (chord === bindings.sidebar) {
        e.preventDefault();
        collapse(!collapsed);
      }
    }
    window.addEventListener('keydown', shortcut);
    return () => window.removeEventListener('keydown', shortcut);
  }, [collapse, collapsed, drawer, newSession, settings, shortcuts, openPicker, bindings]);
  if (collapsed) return null;
  return <SidebarLayout drawer={drawer} close={() => collapse(true)}>
    <div className="brand" data-tauri-drag-region>
      <Logo/><span className="grow" data-tauri-drag-region/>
      <IconButton icon="side" size={20} aria-keyshortcuts={bindings.sidebar} label={t('nav.collapse')} onClick={() => collapse(true)}/>
    </div>
    <div className="side-list scroll">
      <div className="side-tabs">
        <a className="side-row" href={newSession} aria-keyshortcuts={bindings.newSession} aria-current={path === '/' ? 'page' : undefined}>
          <Icon name={welcome ? 'folderplus' : 'compose'} size={20}/><span className="grow">{t(welcome ? 'nav.projectOpen' : 'nav.newSession')}</span>
        </a>
        {welcome
          ? <a className="side-row" href={settings}><Icon name="settings" size={19}/>{t('nav.general')}</a>
          : <>
            <button className="side-row" aria-keyshortcuts={bindings.search} aria-haspopup="dialog" onClick={() => openPicker('search')}>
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
          </>}
      </div>
      <div className="side-title">
        <h2 className="grow">{t('nav.projects')}</h2>
        <IconButton small icon="folderplus" label={t('nav.projectDialog')} aria-haspopup="dialog" onClick={() => openPicker('projects')}/>
      </div>
      {projects.map(p => <ProjectList key={p.id ?? p.name} project={p} now={now} current={project === p} route={route} forget={forget}/>)}
      {welcome ? <p className="welcome-history small mute">{t('nav.noRecent')}</p> :
        <a className="side-row side-history" title={t('nav.sessions', { count: sessions.length })}
          href={href('/history', options)} aria-current={path === '/history' ? 'page' : undefined}>
          <Icon name="clock" size={17}/>{t('nav.allSessions')}
        </a>}
    </div>
    <div className="side-foot">
      <ProfileMenu project={options.project} settings={settings}/>
      <a className="icon-btn" href={settings} title={t('nav.settings')} aria-label={t('nav.settings')}
        aria-keyshortcuts={bindings.settings} aria-current={section === 'settings' || undefined}><Icon name="gear" size={19}/></a>
    </div>
  </SidebarLayout>;
});
