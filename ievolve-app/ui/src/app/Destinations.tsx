import { useState } from 'react';
import { Icon, IconButton } from '../components/ui';
import type { Project } from '../domain/types';
import { useT } from '../i18n';
import { activity, entries, inSession, matches, projectId, statusLabel, useLibrary, useMinute } from '../pages/library/catalog';
import { StatusIcon } from '../pages/library/Picker';
import { destinations, href, type Destination } from './routes';

type Props = {
  path: Destination;
  projects: Project[];
  project?: Project;
  onProjects: () => void;
};

const extensions = [
  ['/manage/skills', 'skill', 'nav.skills', 'nav.skillsInfo'],
  ['/manage/mcp', 'plug', 'nav.mcp', 'nav.mcpInfo'],
  ['/manage/executors', 'agent', 'nav.executors', 'nav.executorsInfo'],
  ['/manage/access', 'shield', 'nav.access', 'nav.accessInfo'],
] as const;

function Plugins({ project }: Pick<Props, 'project'>) {
  const t = useT();
  return <>
    <p className="desk-description">{t('nav.pluginsHint')}</p>
    <div className="desktop-plugins">
      {extensions.map(([url, icon, title, detail]) => <a key={url} href={href(url, project ? {project:projectId(project)} : {})}>
        <Icon name={icon} size={22}/>
        <span><strong>{t(title)}</strong><small>{t(detail)}</small></span>
        <Icon name="right" size={16}/>
      </a>)}
    </div>
  </>;
}

function Spaces({ projects, query, onProjects }: Pick<Props,'projects' | 'onProjects'> & {query:string}) {
  const t = useT();
  const available = projects.filter(p => p.available !== false);
  const visible = available.filter(p => matches(query, p.name) || p.sessions.some(s => matches(query,p.name,s.name)));
  if (!visible.length) return <p className="desk-empty">{available.length ? t('nav.noMatches') :
    <button className="tool-btn" onClick={onProjects}><Icon name="folderplus"/>{t('nav.projectDialog')}</button>}</p>;
  return <div className="space-list">
    {visible.map(p => {
      const options = {project:projectId(p)};
      const chats = entries([p]).filter(row => inSession(row,query));
      return <section key={options.project}>
        <header>
          <Icon name="folder" size={19}/><h2 className="clip" title={p.name}>{p.name}</h2>
          <small>{t('nav.chatsCount',{count:p.sessions.length})}</small>
          <a className="icon-btn" href={href('/',options)} aria-label={t('nav.newSessionIn',{project:p.name})}><Icon name="compose" size={16}/></a>
        </header>
        <div className="space-actions">
          <a href={href('/manage/memory',options)}><Icon name="book" size={15}/>{t('nav.memory')}</a>
          <a href={href('/manage/packs',options)}><Icon name="pack" size={15}/>{t('nav.packs')}</a>
          <a href={href('/settings/project',options)}><Icon name="gear" size={15}/>{t('nav.projectSettings')}</a>
        </div>
        {chats.slice(0,query ? chats.length : 3).map(row => <a className="space-chat" key={row.id} href={row.url}>
          <StatusIcon status={row.status}/><bdi className="clip">{row.title}</bdi>
        </a>)}
      </section>;
    })}
  </div>;
}

const filters = ['allProjects','pendingChats','activeChats','historyCompleted'] as const;
function Reviews({ projects, query }: Pick<Props,'projects'> & {query:string}) {
  const t = useT();
  const now = useMinute();
  const [filter,setFilter] = useState<typeof filters[number]>('allProjects');
  const library = useLibrary(projects);
  const rows = library.rows.filter(row => row.project.available !== false && row.session.route !== '/monitor/compare' && inSession(row,query) &&
    (filter === 'allProjects' || (filter === 'historyCompleted' ? row.status === 'done' : filter === 'activeChats' ?
      row.status === 'now' || row.status === 'term' : row.status === 'ask' || row.status === 'bad')));
  return <>
    <div className="desk-filters" role="group" aria-label={t('nav.historyState')}>
      {filters.map(key => <button key={key} aria-pressed={filter === key} onClick={() => setFilter(key)}>{t(`nav.${key}`)}</button>)}
    </div>
    <div className="review-rows">
      {library.partial && <p role="status">{t('nav.catalogPartial')}</p>}
      {!rows.length && <p className="desk-empty">{t(query || filter !== 'allProjects' ? 'nav.noMatches':'nav.noChatsReview')}</p>}
      {rows.map(row => <article key={row.id}>
        <StatusIcon status={row.status}/>
        <div><a className="clip" href={row.url} title={row.title}>{row.title}</a>
          <small className="clip">{row.project.name} · {t(statusLabel[row.status])} {activity(row.session.when, now)}</small>
        </div>
        <a href={href(`/session/${row.id}`,{scene:'check'})} className="icon-btn" title={t('nav.reviewStatus')} aria-label={t('nav.reviewStatus')}><Icon name="shieldok" size={17}/></a>
        <a href={href(`/session/${row.id}`,{scene:'review'})} className="review-open"><Icon name="review" size={16}/>{t('nav.reviewOpen')}</a>
      </article>)}
    </div>
  </>;
}

export function Destinations({ path, projects, project, onProjects }: Props) {
  const t = useT();
  const [query, setQuery] = useState('');
  const search = t(path === '/reviews' ? 'nav.reviewSearch' : 'nav.spaceSearch');
  return <main className="desktop-destination scroll" data-ready>
    <div className="destination-content">
      <header><h1>{t(destinations[path])}</h1>
        {path === '/spaces' && <IconButton label={t('nav.projectDialog')} icon="folderplus" onClick={onProjects}/>}
      </header>
      {path !== '/plugins' && <label className="desk-search">
        <Icon name="search" size={17}/><input type="search" aria-label={search} placeholder={search} value={query} onChange={e=>setQuery(e.target.value)}/>
      </label>}
      {path === '/spaces' ? <Spaces query={query} projects={projects} onProjects={onProjects}/> :
        path === '/reviews' ? <Reviews query={query} projects={projects}/> : <Plugins project={project}/>}
    </div>
  </main>;
}
