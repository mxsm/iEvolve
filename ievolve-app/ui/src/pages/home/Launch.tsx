import { useState } from 'react';
import { href } from '../../app/routes';
import { useView } from '../../backend/context';
import { Icon } from '../../components/ui';
import type { Project } from '../../domain/types';
import { useT } from '../../i18n';
import { activity, entries, projectId, useMinute } from '../library/catalog';
import { ProjectPicker } from '../library/Picker';

export function Targets({ project, projects, live, reading }: { project: string; projects: Project[]; live?: boolean; reading?: boolean }) {
  const t = useT();
  const current = projects.find(p => projectId(p) === project);
  const [switching, show] = useState(false);
  const { snapshot } = useView('composer', { project, files: false });
  const branch = snapshot?.data?.branch;
  const name = current?.name ?? t('nav.project');
  return <div className="home-meta">
    <button type="button" aria-label={t('home.project', { name })} aria-haspopup="dialog" onClick={() => show(true)}>
      <Icon name="folder" size={17}/><bdi className="clip" title={name}>{name}</bdi>
    </button>
    {branch && <button type="button" aria-label={t('home.branch', { branch })} aria-haspopup="dialog"
      title={t('home.branch', { branch })} onClick={() => show(true)}>
      <Icon name="branch" size={16}/><bdi className="clip home-branch">{branch}</bdi>
    </button>}
    {reading && <span className="home-read-badge"><Icon name="eye" size={15}/>{t('home.read')}</span>}
    {switching && <ProjectPicker current={current} projects={projects} live={!!live} dismiss={() => show(false)}/>}
  </div>;
}

export function Resume({ current }: { current?: Project }) {
  const t = useT();
  const now = useMinute();
  const first = current && current.available !== false ? entries([current])[0] : undefined;
  if (!first) return null;
  return <a className="home-resume" href={first.url}>
    <Icon name="clock" size={20}/>
    <div><b>{t('home.resume')}</b>{' '}
      <span><bdi className="clip" title={first.title}>{first.title}</bdi>
        {first.session.when && <small>{activity(first.session.when, now)}</small>}</span>
    </div>
    <Icon name="arrow" size={19}/>
  </a>;
}

export function ModelLink({ project }: { project: string }) {
  const t = useT();
  const { snapshot } = useView('settings', {});
  return <a className="home-model" href={href('/settings/model', { project })} title={t('nav.model')}>
    <Icon name="cpu" size={17}/><span className="clip">{snapshot?.data?.current ?? t('nav.model')}</span>
    <Icon name="right" size={13}/>
  </a>;
}
