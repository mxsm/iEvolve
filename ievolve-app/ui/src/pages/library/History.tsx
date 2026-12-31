import { Button, Icon } from '../../components/ui';
import type { Project, Status } from '../../domain/types';
import { useT } from '../../i18n';
import { activity, inSession, projectId, statusLabel, useLibrary, useMinute, type Row } from './catalog';
import { StatusIcon } from './Picker';
import './library.css';

type Filters = { query: string; project: string; status: string };
export const initialFilters: Filters = { query: '', project: '', status: '' };

function SessionRow({ row, now }: { row: Row; now: number }) {
  const t = useT();
  const { status, session, project, who, title } = row;
  const action = status === 'ask' ? 'nav.reviewRequest' : status === 'bad' ? 'nav.viewFailure' :
    status === 'now' || status === 'term' ? 'nav.viewProgress' : 'nav.viewDetails';
  const available = project.available !== false;
  return <tr>
    <th scope="row"><span className="library-task">
      <Icon name={status === 'term' ? 'terminal' : status === 'bad' ? 'bug' : 'doc'} size={19}/>
      <bdi className="clip" title={title}>{title}</bdi>
    </span>{who && <small className="history-agent clip" title={who}>{who}</small>}</th>
    <td><bdi className="clip" title={project.name}>{project.name}</bdi></td>
    <td><span className="clip" title={who}>{who || '—'}</span></td>
    <td title={session.when}>{activity(session.when, now) ?? '—'}</td>
    <td><span className="library-badge" data-status={status}><StatusIcon status={status}/>{t(statusLabel[status])}</span></td>
    <td>{available ? <a className="library-link" href={row.url} data-attention={status === 'ask' || undefined}>
      {t(action)}<span className="sr"> {title}</span><Icon name="right" size={15}/>
    </a> : <span title={t('nav.unavailableSession')}>{t('nav.unavailable')}</span>}</td>
  </tr>;
}

export function History({ projects, filters, onChange, search }: {
  projects: Project[]; filters: Filters; onChange: (value: Filters) => void; search: () => void;
}) {
  const t = useT();
  const { rows, partial } = useLibrary(projects);
  const now = useMinute();
  const { project, status, query } = filters;
  const visible = rows.filter(row => (!project || projectId(row.project) === project) &&
    (!status || row.status === status) && inSession(row, query));
  const filtered = project || status || query;
  return <main className="library-history scroll" data-ready>
    <div className="library-body">
      <header>
        <h1>{t('nav.historyTitle')}</h1>
        <Button onClick={search}><Icon name="search" size={17}/>{t('nav.search')}</Button>
      </header>
      <p>{t('nav.historyHint')}</p>
      <div className="history-filters">
        <label className="library-input">
          <Icon name="search" size={17}/>
          <input type="search" aria-label={t('nav.findSession')} value={query} placeholder={t('nav.findSession')}
            onChange={e => onChange({ ...filters, query: e.target.value })}/>
        </label>
        <select value={project} aria-label={t('nav.historyProject')} onChange={e => onChange({ ...filters, project: e.target.value })}>
          <option value="">{t('nav.historyAll')}</option>
          {projects.map(p => <option key={projectId(p)} value={projectId(p)}>{p.name}</option>)}
        </select>
        <select value={status} aria-label={t('nav.historyState')} onChange={e => onChange({ ...filters, status: e.target.value })}>
          <option value="">{t('nav.statusAll')}</option>
          {(Object.keys(statusLabel) as Status[]).map(key => <option key={key} value={key}>{t(statusLabel[key])}</option>)}
        </select>
        {filtered && <button className="library-link" onClick={() => onChange(initialFilters)}>{t('nav.clearFilters')}</button>}
      </div>
      <h2>{t('nav.recentSessions')}<small role="status">{t('nav.sessions', { count: visible.length })}</small></h2>
      {partial && <p className="library-note" role="status">{t('nav.catalogPartial')}</p>}
      {visible.length > 0 ? <div className="history-list scroll" tabIndex={0} role="region" aria-label={t('nav.recentSessions')}>
        <table>
          <thead><tr>{(['sessionTask', 'sessionProject', 'sessionAgent', 'activity', 'sessionStatus', 'sessionAction'] as const)
            .map(key => <th scope="col" key={key}>{t(`nav.${key}`)}</th>)}</tr></thead>
          <tbody>{visible.map(row => <SessionRow key={row.id} row={row} now={now}/>)}</tbody>
        </table>
      </div> : <div className="history-empty" role="status">
        <Icon name="clock" size={30}/>
        {t(filtered ? 'nav.noMatches' : 'nav.nothingSaved')}
      </div>}
      <footer><Icon name="disk" size={16}/>{t('nav.localOnly')}</footer>
    </div>
  </main>;
}
