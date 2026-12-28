import { useEffect, useRef, useState } from 'react';
import { ChoiceMenu, Icon, IconButton, Logo, Mark } from '../components/ui';
import type { Project, SessionSummary } from '../domain/types';
import { formatNumber, useT } from '../i18n';
import { href, sections, titles, type Route } from './routes';
import { setTheme, themes, type Theme } from './theme';

function SessionLink({ item, route }: { item: SessionSummary; route: Route }) {
  const t = useT();
  return <a className="side-row sm" aria-current={item.id === route.id ? 'page' : undefined}
    href={href(item.route ?? `/session/${item.id}`)}>
    <span className="slot">{item.status === 'term'
      ? <span className="c-term"><Icon name="term" size={15}/><span className="sr">{t('nav.terminal')}</span></span>
      : item.status === 'idle' ? <><Mark kind="idle"/><span className="sr">{t('common.statusStopped')}</span></>
        : item.status === 'done' ? <span className="sr">{t('nav.completed')}</span> : <Mark label kind={item.status}/>}</span>
    <span className="clip grow">{item.name}</span>
    {item.when && <span className="count">{item.when}</span>}
  </a>;
}

type Forget = (id: string) => void;

function ProjectList({ project, route, forget }: { project: Project; route: Route; forget?: Forget }) {
  const t = useT();
  const [open, setOpen] = useState(project.sessions.length > 0);
  return <>
    <div className="side-project">
      <button aria-expanded={open} onClick={() => setOpen(!open)}>
        <Icon name="right" size={14}/><Icon name="folder" size={17}/>{project.name}
      </button>
      {forget ? <IconButton small icon="close" label={t('nav.forget', { project: project.name })}
        onClick={() => { if (project.id) forget(project.id); }}/> :
        <a className="icon-btn s" href={href('/', { project: project.name })} aria-label={t('nav.newSessionIn', { project: project.name })}><Icon name="plus"/></a>}
    </div>
    {open && (project.sessions.length
      ? project.sessions.map(item => <SessionLink key={item.id} item={item} route={route}/>)
      : <p className="mute small side-row">{t(project.available === false ? 'nav.unavailable' : 'nav.noSessions')}</p>)}
  </>;
}

type Props = { readOnly?: boolean; projects: Project[]; route: Route; theme: Theme; collapse: () => void; forget?: Forget };

export function Sidebar({ readOnly, projects, route, theme, collapse, forget }: Props) {
  const t = useT();
  const [search, setSearch] = useState(false);
  const [query, setQuery] = useState('');
  const input = useRef<HTMLInputElement>(null);
  const sessions = projects.flatMap(p => p.sessions);
  const waiting = sessions.filter(s => s.status === 'ask').length;
  const { section, path } = route;
  useEffect(() => {
    function shortcut(e: KeyboardEvent) {
      if (!e.ctrlKey || e.isComposing || e.key.toLowerCase() !== 'k') return;
      e.preventDefault();
      setSearch(true);
      input.current?.focus();
    }
    window.addEventListener('keydown', shortcut);
    return () => window.removeEventListener('keydown', shortcut);
  }, []);
  useEffect(() => { setSearch(false); setQuery(''); }, [path]);
  const matches = sessions.filter(s => s.name.toLowerCase().includes(query.trim().toLowerCase()));

  return <nav className="sidebar" aria-label={t('nav.sidebar')} onKeyDown={event => {
    if (search && event.key === 'Escape' && !event.nativeEvent.isComposing && !event.defaultPrevented) {
      // Dismissing search must not also reject an approval or interrupt a task.
      event.preventDefault();
      setSearch(false);
    }
  }}>
    <div className="brand" data-tauri-drag-region>
      <Logo/><span className="grow" data-tauri-drag-region/>
      <IconButton icon="side" label={t('nav.collapse')} onClick={collapse}/>
    </div>
    <div className="side-tabs">
      {([['develop', '/', 'develop'], ['monitor', '/monitor', 'pulse'], ['manage', '/manage/memory', 'boxes']] as const)
        .map(([key, to, icon]) => <a key={key} href={href(to)} aria-current={section === key || undefined}>
          <Icon name={icon} size={15}/>{t(titles[key])}
          {key === 'monitor' && waiting > 0 && <span className="badge" aria-label={t('nav.waiting', { count: waiting })}>{formatNumber(waiting)}</span>}
        </a>)}
    </div>
    <div className="side-list scroll">
      {search ? <>
        <div className="side-box">
          <input className="grow" autoFocus ref={input} value={query} placeholder={t('nav.search')} aria-label={t('nav.keywords')}
            onChange={e => setQuery(e.target.value)}/>
          <IconButton small label={t('nav.closeSearch')} icon="close" onClick={() => setSearch(false)}/>
        </div>
        {matches.map(item => <SessionLink key={item.id} item={item} route={route}/>)}
        {!matches.length && <p className="side-title">{t('nav.noMatches')}</p>}
      </> : section === 'develop' ? <>
        {(!forget || projects.some(p => p.available)) && <a className="side-box" href={href('/')}><Icon name="compose"/><span className="grow">{t('nav.newSession')}</span>{!forget && <span className="count">Ctrl N</span>}</a>}
        <button className="side-row" onClick={() => setSearch(true)}><Icon name="search"/><span className="grow">{t('nav.search')}</span><span className="count">Ctrl K</span></button>
        <h2 className="side-title">{t('nav.projects')}</h2>
        {projects.map(project => <ProjectList key={project.id ?? project.name} project={project} route={route} forget={forget}/>)}
        <button className="side-row small mute" onClick={() => setSearch(true)}><Icon name="clock" size={16}/>{t('nav.sessions', { count: sessions.length })}<Icon name="right" size={14}/></button>
      </> : <>
        <h2 className="side-title">{t(titles[section])}</h2>
        {sections[section]
          .map(([to, text, icon]) => <a className="side-row" key={to} href={href(to)} aria-current={path === to ? 'page' : undefined}><Icon name={icon}/>{t(text)}</a>)}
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
      {!forget && <a className="sandbox" href={href('/setup')}><Icon name="shieldok" size={16}/><span className="grow">{t('nav.sandbox')}</span>{readOnly ? <span className="c-sun">{t('nav.viewOnly')}</span> : <span className="c-ok">{t('nav.enabled')}</span>}</a>}
      <div className="bottom">
        <a className="side-row" href={href('/settings/general')} aria-current={section === 'settings' || undefined}><Icon name="settings"/>{t('nav.settings')}</a>
        {forget ? <a className="icon-btn" aria-label={t('nav.switchTheme')} href={href('/settings/appearance')}><Icon name={theme === 'light' ? 'moon' : 'sun'}/></a> :
          <ChoiceMenu className="icon-btn" label={t('nav.switchTheme')} value={theme} options={themes.map(({ key, name }) => ({ key, name: t(name) }))}
            onChange={setTheme} showValue={<Icon name={theme === 'light' ? 'moon' : 'sun'}/>}/>}
      </div>
    </div>
  </nav>;
}
