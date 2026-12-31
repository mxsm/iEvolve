import { useReducer } from 'react';
import { href, type Route } from '../../app/routes';
import { SectionFrame } from '../../app/SectionFrame';
import { SectionNav } from '../../app/SectionNav';
import { useView } from '../../backend/context';
import { Icon, IconButton } from '../../components/ui';
import type { KnowledgeChange, Project } from '../../domain/generated';
import { useT } from '../../i18n';
import { Decisions } from './Management';
import { Memories, pendingRecord } from './ProjectRecords';
import { Versions } from './PackReview';
import './project-records.css';

export type SubmitKnowledge = (change: KnowledgeChange) => void;

export function Knowledge({ projects, route }: { projects: Project[]; route: Route }) {
  const t = useT();
  const selected = route.project ? projects.find(row => row.id === route.project) : projects[0];
  const project = selected?.id;
  const [tick, refresh] = useReducer(n => n + 1, 0);
  const { snapshot, error } = useView('knowledge', project ? { project } : undefined, route.path + ':' + tick);
  const data = snapshot?.data;
  const pending = data && data.proposals.length + data.memories.filter(pendingRecord).length;
  const scope = project ? { project } : undefined;
  return <SectionFrame page={route.path + (project ?? '')} title={t('nav.projectMemory')}
    action={<div className="record-tools">
      <a href={href('/settings/project', scope)} className="project-limit">
        <Icon name="lock" size={16}/>{t('memory.scopeProject')}
      </a>
      {!!projects.length && <select value={project ?? ''} aria-label={t('nav.project')}
        onChange={e => { location.hash = href(route.path, { project: e.target.value }); }}>
        {!selected && <option disabled value="">—</option>}
        {projects.map(row => <option key={row.id} value={row.id}>{row.name}</option>)}
      </select>}
      {project && <IconButton label={t('memory.reload')} icon="reload" onClick={refresh}/>}
    </div>}
    navigation={<SectionNav route={route} project={selected} pending={pending}/>}
    aside={<a href={href('/settings/learning', scope)} className="section-link small">
      {t('memory.manageScope')}<Icon name="right" size={15}/>
    </a>}>
    <main className="knowledge page project-records">
      {!project || !selected ? <p className="state-page" role="status">
        {t(projects.length ? 'memory.noneSelected' : 'nav.noProjects')}
      </p> : <Decisions modal key={project} project={project} refresh={refresh}>{act => {
        if (!data) return <p className="state-page" role="status">{error ?? t('common.loading')}</p>;
        const submit: SubmitKnowledge = change => act({ type: 'manageKnowledge', project, revision: data.revision, change });
        return route.path === '/manage/packs' ? <Versions data={data} project={project} submit={submit}/> :
          <Memories key={route.path} data={data} project={selected} pending={route.path === '/manage/suggestions'} submit={submit}/>;
      }}</Decisions>}
    </main>
  </SectionFrame>;
}
