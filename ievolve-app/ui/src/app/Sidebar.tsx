import { useEffect, useRef, useState } from 'react';
import { ChoiceMenu, Icon, IconButton, Logo, Mark } from '../components/ui';
import type { Project, SessionSummary } from '../domain/types';
import { href, sections, titles, type Route } from './routes';
import { setTheme, themes, type Theme } from './theme';

function SessionLink({ item, route }: { item: SessionSummary; route: Route }) {
  return <a className="side-row sm" aria-current={item.id === route.id ? 'page' : undefined}
    href={href(item.route ?? `/session/${item.id}`)}>
    <span className="slot">{item.status === 'term'
      ? <span className="c-term"><Icon name="term" size={15}/><span className="sr">终端</span></span>
      : item.status === 'done' ? <span className="sr">已完成</span> : <Mark label kind={item.status}/>}</span>
    <span className="clip grow">{item.name}</span>
    {item.when && <span className="count">{item.when}</span>}
  </a>;
}

function ProjectList({ project, route }: { project: Project; route: Route }) {
  const [open, setOpen] = useState(project.sessions.length > 0);
  return <>
    <div className="side-project">
      <button aria-expanded={open} onClick={() => setOpen(!open)}>
        <Icon name="right" size={14}/><Icon name="folder" size={17}/>{project.name}
      </button>
      <a className="icon-btn s" href={href('/', { project: project.name })} aria-label={project.name + ' 新会话'}><Icon name="plus"/></a>
    </div>
    {open && (project.sessions.length
      ? project.sessions.map(item => <SessionLink key={item.id} item={item} route={route}/>)
      : <p className="mute small side-row">还没有会话</p>)}
  </>;
}

type Props = { readOnly?: boolean; projects: Project[]; route: Route; theme: Theme; collapse: () => void };

export function Sidebar({ readOnly, projects, route, theme, collapse }: Props) {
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

  return <nav className="sidebar" aria-label="侧栏" onKeyDown={event => {
    if (search && event.key === 'Escape' && !event.nativeEvent.isComposing && !event.defaultPrevented) {
      // Dismissing search must not also reject an approval or interrupt a task.
      event.preventDefault();
      setSearch(false);
    }
  }}>
    <div className="brand" data-tauri-drag-region>
      <Logo/><span className="grow" data-tauri-drag-region/>
      <IconButton icon="side" label="收起侧栏" onClick={collapse}/>
    </div>
    <div className="side-tabs">
      {([['develop', '/', 'develop'], ['monitor', '/monitor', 'pulse'], ['manage', '/manage/memory', 'boxes']] as const)
        .map(([key, to, icon]) => <a key={key} href={href(to)} aria-current={section === key || undefined}>
          <Icon name={icon} size={15}/>{titles[key]}
          {key === 'monitor' && waiting > 0 && <span className="badge" aria-label={waiting + ' 个任务等你决定'}>{waiting}</span>}
        </a>)}
    </div>
    <div className="side-list scroll">
      {search ? <>
        <div className="side-box">
          <input className="grow" autoFocus ref={input} value={query} placeholder="搜索会话" aria-label="关键词"
            onChange={e => setQuery(e.target.value)}/>
          <IconButton small label="退出搜索" icon="close" onClick={() => setSearch(false)}/>
        </div>
        {matches.map(item => <SessionLink key={item.id} item={item} route={route}/>)}
        {!matches.length && <p className="side-title">没有匹配的会话</p>}
      </> : section === 'develop' ? <>
        <a className="side-box" href={href('/')}><Icon name="compose"/><span className="grow">新会话</span><span className="count">Ctrl N</span></a>
        <button className="side-row" onClick={() => setSearch(true)}><Icon name="search"/><span className="grow">搜索会话</span><span className="count">Ctrl K</span></button>
        <h2 className="side-title">项目</h2>
        {projects.map(project => <ProjectList key={project.name} project={project} route={route}/>)}
        <button className="side-row small mute" onClick={() => setSearch(true)}><Icon name="clock" size={16}/>全部 {sessions.length} 个会话<Icon name="right" size={14}/></button>
      </> : <>
        <h2 className="side-title">{titles[section]}</h2>
        {sections[section].map(([to, text, icon]) => <a className="side-row" key={to} href={href(to)} aria-current={path === to ? 'page' : undefined}><Icon name={icon}/>{text}</a>)}
        {section === 'monitor' && <div className="monitor-counts">
          <h2 className="side-title">任务状态</h2>
          {([['ask', '等你决定'], ['now', '正在做'], ['bad', '已中断'], ['done', '做完了']] as const).map(([key, title]) =>
            <div className="side-row small" key={key}>
              <Mark kind={key === 'done' ? 'ok' : key}/><span className="grow">{title}</span>
              <span className={key === 'ask' && waiting ? 'badge' : 'count'}>{sessions.filter(item => item.status === key).length}</span>
            </div>)}
        </div>}
      </>}
    </div>
    <div className="side-foot">
      <a className="sandbox" href={href('/setup')}><Icon name="shieldok" size={16}/><span className="grow">本地沙箱</span>{readOnly ? <span className="c-sun">仅查看</span> : <span className="c-ok">已启用</span>}</a>
      <div className="bottom">
        <a className="side-row" href={href('/settings/general')} aria-current={section === 'settings' || undefined}><Icon name="settings"/>设置</a>
        <ChoiceMenu className="icon-btn" label="切换主题" value={theme} options={themes}
          onChange={setTheme} showValue={<Icon name={theme === 'light' ? 'moon' : 'sun'}/>}/>
      </div>
    </div>
  </nav>;
}
