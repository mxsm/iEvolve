import { memo, useContext, useEffect, useId, useRef, useState } from 'react';
import { useLocalPreference, writePreference } from './localPreference';
import { Icon, IconButton, Menu, Mark } from '../components/ui';
import type { Project, SessionSummary } from '../domain/types';
import { formatNumber, useT } from '../i18n';
import { isKnowledge, href, type Route } from './routes';
import { activity, entries, projectId, useMinute } from '../pages/library/catalog';
import { ChatActions, ChatOptions, updateChat } from './ChatActions';
import { LocalUser } from './shared';
import { useProfile } from './profile';
import { BrowserDock } from './BrowserDock';
import { SidebarLayout } from './SidebarLayout';
import { ProfileMenu } from './ProfileMenu';
import { canNavigate, chordOf, useBindings } from './shortcuts';

const SessionLink = memo(function SessionLink({ item, current, now }: { item: SessionSummary; current: boolean; now: number }) {
  const t = useT();
  const chats = useContext(ChatOptions);
  const unread = chats.get(item.id)?.unread;
  return <div className="thread-link" onContextMenu={e => {
    if (e.target instanceof Element && e.target.closest('dialog')) return;
    e.preventDefault();
    e.currentTarget.querySelector<HTMLButtonElement>('.row-actions > button')?.click();
  }}><a className="side-row sm" aria-current={current ? 'page' : undefined}
    onClick={() => { if (unread) updateChat(chats,item.id,{unread:false}); }}
    title={item.name} href={href(item.route ?? `/session/${item.id}`)}>
    {unread && <span className="unread-dot" role="img" aria-label={t('nav.unread')}/>}
    <span className="side-status">{item.status === 'term'
      ? <span className="c-term"><Icon name="terminal" size={15}/><span className="sr">{t('nav.terminal')}</span></span>
      : item.status === 'idle' ? <><Mark kind="idle"/><span className="sr">{t('common.statusStopped')}</span></>
        : item.status === 'done' ? <span className="sr">{t('nav.completed')}</span> : <Mark size={15} label kind={item.status}/>}</span>
    <bdi className="clip grow">{item.name}</bdi>
    {item.when && <span className="count" title={item.when}>{activity(item.when, now)}</span>}
  </a><ChatActions item={item}/></div>;
});

type Forget = (id: string) => void;

const emblems = ['🏅','🚀','🧩','📦','🌿','🛠️','💡','🧪','📚','🌎','🎨',''];

function ProjectEmblem({label, value, save}: {label:string; value:string; save:(icon:string)=>void}) {
  const id = useId();
  const menu = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  return <>
    <button ref={trigger} className="icon-btn s" popoverTarget={id} aria-label={label} title={label}>
      <Icon name="palette" size={15}/>
    </button>
    <div ref={menu} id={id} className="emblem-menu" popover="auto" role="group" aria-label={label}
      onToggle={e => {
        if (e.newState !== 'open' || !trigger.current) return;
        const rect = trigger.current.getBoundingClientRect();
        const zoom = Number(document.documentElement.style.zoom) || 1;
        const el = e.currentTarget;
        el.style.left = Math.max(8,rect.right / zoom - el.offsetWidth) + 'px';
        el.style.top = Math.min(rect.bottom / zoom + 4,innerHeight / zoom - el.offsetHeight - 8) + 'px';
        el.querySelector<HTMLButtonElement>('[aria-pressed=true]')?.focus({preventScroll:true});
      }}>
      {emblems.map(icon => <button key={icon} aria-pressed={value === icon} aria-label={icon || label}
        onClick={() => { save(icon); menu.current?.hidePopover(); trigger.current?.focus(); }}>
        {icon || <Icon name="folder" size={17}/>}
      </button>)}
    </div>
  </>;
}

function ProjectList({ project, route, current, forget, now, pinned, pin }: { pinned:boolean; pin:()=>void; now: number; project: Project; route: Route; current: boolean; forget?: Forget }) {
  const t = useT();
  const [open, setOpen] = useState(current || pinned || project.sessions.length > 0);
  const [expanded, expand] = useState<boolean>();
  const emblemKey = 'projectEmblem.' + projectId(project);
  const saved = useLocalPreference(emblemKey);
  const symbol = saved !== null && emblems.includes(saved) ? saved : pinned ? '🚀' : '🏅';
  const limit = 8;
  const beyondLimit = project.sessions.slice(limit).some(s => s.id === route.id);
  const showAll = expanded ?? beyondLimit;
  const chats = showAll ? project.sessions : project.sessions.slice(0,limit);
  useEffect(() => { if (current) setOpen(true); }, [current, route.id]);
  useEffect(() => { if (beyondLimit) expand(true); }, [route.id,beyondLimit]);
  return <div className="project-tree">
    <div className="side-project">
      <button aria-expanded={open} onClick={() => setOpen(!open)}>
        <Icon name="right" size={14}/>
        {symbol ? <span className="project-emblem" aria-hidden="true">{symbol}</span> : <Icon name="folder" size={16}/>}
        <bdi className="clip" title={project.name}>{project.name}</bdi>
      </button>
      <ProjectEmblem label={t('nav.projectEmblem',{name:project.name})} value={symbol}
        save={icon => writePreference(emblemKey,icon)}/>
      <IconButton small icon="pin" aria-pressed={pinned} label={t(pinned ? 'nav.unpinProject' : 'nav.pinProject',{name:project.name})} onClick={pin}/>
      {project.available !== false && <a className="icon-btn s" href={href('/', { project: project.id ?? project.name })}
        aria-label={t('nav.newSessionIn', { project: project.name })}><Icon name="compose" size={16}/></a>}
      {forget && project.id && <IconButton small icon="close" label={t('nav.forget', { project: project.name })}
        onClick={() => { if (project.id) forget(project.id); }}/>}
    </div>
    {open && (project.sessions.length
      ? chats.map(item => <SessionLink key={item.id} item={item} now={now} current={item.id === route.id}/>)
      : <p className="mute small side-row">{t(project.available === false ? 'nav.unavailable' : 'nav.noSessions')}</p>)}
    {open && project.sessions.length > limit && <button className="side-row side-more" aria-expanded={showAll}
      onClick={() => expand(!showAll)}>{t(showAll ? 'nav.fewer' : 'nav.seeAll')}</button>}
  </div>;
}

const pinKey = 'pinnedProjects';
function readPins(): string[] {
  try {
    const ids: unknown = JSON.parse(localStorage.getItem(pinKey) ?? '[]');
    if (Array.isArray(ids)) return ids.filter(id => typeof id === 'string');
  } catch { /* Storage can be unavailable. */ }
  return [];
}

export type PickerMode = 'search' | 'projects' | 'commands';

type Props = {
  projects: Project[];
  route: Route;
  collapsed: boolean;
  drawer: boolean;
  collapse: (value: boolean) => void;
  forget?: Forget;
  openPicker: (mode: PickerMode) => void;
  turnSlot?: (slot: HTMLDivElement | null) => void;
};

// Attaching the session toolbar renders the shell again with the same navigation.
export const Sidebar = memo(function Sidebar({ projects, route, collapsed, collapse, drawer, forget, openPicker, turnSlot }: Props) {
  const t = useT();
  const now = useMinute();
  const browser = useContext(BrowserDock);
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
  const local = useContext(LocalUser);
  const user = useProfile().name || local || t('nav.profile.fallback');
  const [recent, sort] = useState(false);
  const [revealed, reveal] = useState<boolean>();
  const more = revealed ?? (section === 'monitor' || section === 'manage');
  const [pins, setPins] = useState(readPins);
  const chats = useContext(ChatOptions);
  const [rename, setRename] = useState<string>();
  const [archive, showArchive] = useState(false);
  const saved = sessions.filter(s => chats.get(s.id)?.pinned);
  const archived = sessions.filter(s => chats.get(s.id)?.archived);
  const visible = projects.map(p => ({...p, sessions:p.sessions.filter(s => {
    const prefs = chats.get(s.id);
    return !prefs?.archived && !prefs?.pinned;
  })}));
  const pinned = visible.filter(p => pins.includes(projectId(p)));
  const other = visible.filter(p => !pins.includes(projectId(p)));
  function tree(p: Project) {
    const key = projectId(p);
    const selected = pins.includes(key);
    return <ProjectList key={key} project={p} now={now} current={projectKey === key} route={route}
      forget={forget} pinned={selected} pin={() => {
        const next = selected ? pins.filter(id => id !== key) : [...pins,key];
        setPins(next);
        try { localStorage.setItem(pinKey,JSON.stringify(next)); } catch { /* Keep in memory. */ }
      }}/>;
  }

  useEffect(() => {
    function shortcut(e: KeyboardEvent) {
      if (!canNavigate(e)) return;
      const chord = chordOf(e);
      if (e.key === 'F1' && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
        e.preventDefault();
        location.hash = shortcuts;
      } else if (e.ctrlKey && !e.metaKey && e.shiftKey && !e.altKey && ['KeyP','KeyO','KeyS'].includes(e.code)) {
        e.preventDefault();
        if (e.code === 'KeyP') openPicker('commands');
        else if (e.code === 'KeyS') collapse(!collapsed);
        else { location.hash = newSession; if (drawer) collapse(true); }
      } else if (e.ctrlKey && !e.metaKey && e.shiftKey && !e.altKey && route.id && ['KeyA','KeyU'].includes(e.code)) {
        e.preventDefault();
        const saved = chats.get(route.id);
        if (e.code === 'KeyA') updateChat(chats,route.id,{archived:!saved?.archived,pinned:false});
        else updateChat(chats,route.id,{unread:!saved?.unread});
      } else if (e.ctrlKey && !e.metaKey && !e.shiftKey && (e.altKey && e.code === 'KeyA' ||
        (e.altKey ? /^Digit[1-6]$/ : /^Digit[1-9]$/).test(e.code))) {
        e.preventDefault();
        const available = projects.filter(p => p.available !== false);
        const latest = entries(available).filter(row => !chats.get(row.id)?.archived);
        const position = Number(e.code.at(-1))-1;
        const grouped = [...saved, ...pinned.flatMap(p => p.sessions),
          ...(recent ? entries(other).map(row => row.session) : other.flatMap(p => p.sessions))];
        const next = e.code === 'KeyA' ? latest.find(row => row.id !== route.id && row.status === 'ask') :
          e.altKey ? latest[position] : latest.find(row => row.id === grouped[position]?.id);
        if (next) {
          if (chats.get(next.id)?.unread) updateChat(chats,next.id,{unread:false});
          location.hash = next.url;
          if (drawer) collapse(true);
        }
      } else if (e.ctrlKey && e.altKey && !e.shiftKey && !e.metaKey && route.id &&
          ['KeyP','KeyR'].includes(e.code)) {
        e.preventDefault();
        if (e.code === 'KeyP') updateChat(chats,route.id,{pinned:!chats.get(route.id)?.pinned,archived:false});
        else setRename(route.id);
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
  }, [collapse, collapsed, drawer, newSession, settings, shortcuts, openPicker, bindings, route.id, chats, projects, recent, pins]);
  const editing = sessions.find(item => item.id === rename);
  const dialog = editing && <ChatActions item={editing} rename={() => setRename(undefined)}/>;
  if (collapsed) return dialog ?? null;
  return <>{dialog}<SidebarLayout drawer={drawer} close={() => collapse(true)}>
    <div className="brand" data-tauri-drag-region>
      <Menu className="app-name" label={'iEvolve · ' + t('nav.commandMenu')} placement="down" trigger={<>iEvolve<Icon name="down" size={13}/></>}>
        {close => <>
          <button role="menuitem" onClick={() => { close(); openPicker('projects'); }}>{t('nav.projectDialog')}</button>
          <a role="menuitem" href={href('/history',options)} onClick={close}>{t('nav.allSessions')}</a>
          <a role="menuitem" href={settings} onClick={close}>{t('nav.settings')}</a>
        </>}
      </Menu>
      <span className="grow" data-tauri-drag-region/>
      <Menu className="icon-btn" trigger={<Icon name="filters" size={16}/>} label={t('nav.recentOrder')} placement="down" align="right">
        {close => [false,true].map(value => <button key={String(value)} role="menuitemradio" aria-checked={recent === value}
          onClick={() => { sort(value); close(); }}><span className="grow">{t(value ? 'nav.recentChats':'nav.groupProjects')}</span>
          {recent === value && <Icon name="check" size={14}/>}</button>)}
      </Menu>
      <IconButton icon="search" size={16} aria-keyshortcuts={bindings.search} label={t('nav.search')} aria-haspopup="dialog" onClick={() => openPicker('search')}/>
      {drawer && <IconButton icon="side" label={t('nav.collapse')} onClick={() => collapse(true)}/>}
    </div>
    <div className="side-list scroll">
      <div className="side-tabs">
        <a className="side-row" href={newSession} aria-keyshortcuts={bindings.newSession} aria-current={path === '/' ? 'page' : undefined}>
          <Icon name={welcome ? 'folderplus' : 'compose'} size={16}/><span className="grow">{t(welcome ? 'nav.projectOpen' : 'nav.newChat')}</span>
        </a>
        <a className="side-row" href={href('/settings/profile', options)} aria-current={path === '/settings/profile' || undefined}>
          <Icon name="user" size={16}/><bdi className="clip">{user}</bdi>
        </a>
        {([['/spaces','spaces','nav.spaces'],['/reviews','review','nav.reviewHub'],['/plugins','modules','nav.plugins']] as const).map(([url,icon,label]) =>
          <a key={url} className="side-row" href={href(url,options)} aria-current={path === url || undefined}>
            <Icon name={icon} size={16}/>{t(label)}
          </a>)}
        <button className="side-row" aria-expanded={more} onClick={() => reveal(!more)}>
          <Icon name="circles" size={16}/><span className="grow">{t('nav.moreMenu')}</span>
          {!more && waiting > 0 && <span className="badge" aria-label={t('nav.waiting',{count:waiting})}>{formatNumber(waiting)}</span>}
        </button>
        {more && <>
            {browser && <button className="side-row" onClick={() => { if (drawer) collapse(true); browser.show(); }}>
              <Icon name="globe" size={16}/><span className="grow">{t('nav.browser')}</span><kbd>Ctrl+T</kbd>
            </button>}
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
      {(pinned.length > 0 || saved.length > 0) && <><div className="side-title"><h2>{t('nav.pinnedChat')}</h2></div>
        {saved.map(item => <SessionLink key={item.id} item={item} current={item.id === route.id} now={now}/>)}
        {pinned.map(tree)}</>}
      <div className="side-title">
        <h2 className="grow">{t(recent ? 'nav.recentChats' : 'nav.projects')}</h2>
        <IconButton small icon="folderplus" label={t('nav.projectDialog')} aria-haspopup="dialog" onClick={() => openPicker('projects')}/>
      </div>
      {recent ? entries(other).map(row => <SessionLink key={row.id} item={row.session} current={route.id === row.id} now={now}/>) : other.map(tree)}
      {welcome ? <p className="welcome-history small mute">{t('nav.noRecent')}</p> :
        <a className="side-row side-history" title={t('nav.sessions', { count: sessions.length })}
          href={href('/history', options)} aria-current={path === '/history' ? 'page' : undefined}>
          <Icon name="clock" size={17}/>{t('nav.allSessions')}
        </a>}
      {archived.length > 0 && <><button className="side-row side-more" aria-expanded={archive}
        onClick={() => showArchive(!archive)}>{t('nav.archivedChats')}<Icon name={archive?'down':'right'} size={14}/></button>
        {archive && archived.map(item => <SessionLink key={item.id} item={item} current={item.id === route.id} now={now}/>)}</>}
    </div>
    <div className="side-foot">
      <ProfileMenu project={options.project} settings={settings}/>
      <div className="side-turn" ref={turnSlot}/>
      <a className="icon-btn" href={settings} title={t('nav.settings')} aria-label={t('nav.settings')}
        aria-keyshortcuts={bindings.settings} aria-current={section === 'settings' || undefined}><Icon name="gear" size={19}/></a>
    </div>
  </SidebarLayout></>;
});
