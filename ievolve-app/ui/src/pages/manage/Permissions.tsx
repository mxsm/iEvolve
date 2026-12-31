import { useState } from 'react';
import { href } from '../../app/routes';
import { useSkillSuggestions } from '../../app/skillSuggestions';
import { useView } from '../../backend/context';
import { Button, Icon, Mark } from '../../components/ui';
import type { AccessChange, Project, ProjectAccess, Traffic, Usage } from '../../domain/generated';
import { formatNumber, useT } from '../../i18n';
import { Management, type Act } from './Management';
import { Disclosure, PreferencesSection, Toggle } from '../settings/Preferences';
import './access.css';
import './tool-settings.css';

type Submit = (change: AccessChange) => void;
type Panel = { data: ProjectAccess; submit: Submit };

function Shelf({data}: Pick<Panel, 'data'>) {
  const t = useT();
  const [name, choose] = useState('');
  const skills = data.skills;
  const current = skills.find(skill => skill.name === name) ?? skills[0];
  if (!current) return null;
  return <div className="live-skills">
    <figure className="skill-shelf">
      <div className="skill-books">
        <div className="skill-directory"><span>{t('access.live.directory', {size: data.directoryBytes})}</span></div>
        {(['builtin', 'user', 'project'] as const).map(origin => {
          const group = skills.filter(s => s.origin === origin);
          if (!group.length) return null;
          return <div key={origin} data-origin={origin} style={{flexGrow: group.reduce((sum, s) => sum + (s.bytes ?? 1), 0)}}>
            {group.map(skill => <button key={skill.name} style={{flexGrow: skill.bytes ?? 1}}
              onClick={() => choose(skill.name)} aria-pressed={current === skill}>
              <b>{skill.name}</b><span>{skill.bytes === null ? '—' : formatNumber(skill.bytes)}</span>
            </button>)}
            <span>{t(`tools.skill.${origin}`)}</span>
          </div>;
        })}
      </div>
      <figcaption className="small mute">{t('access.live.bytes')}</figcaption>
    </figure>
    <div className="actions"><code>{current.path}</code><span className="chip">{t(`tools.skill.${current.usage}`)}</span></div>
  </div>;
}

function Skills({ project, data, submit }: Panel & {project: string}) {
  const t = useT();
  const [suggestions, write] = useSkillSuggestions(project);
  const [failed, report] = useState(false);
  return <>
    {!data.skills.length && <p role="status">{t('tools.skill.empty')}</p>}
    {(['project', 'user', 'builtin'] as const).map(origin => {
      const skills = data.skills.filter(skill => skill.origin === origin);
      if (!skills.length) return null;
      return <PreferencesSection heading={t(`tools.skill.${origin}`)} key={origin}>
        {skills.map(row => <label className="pref-row tool-skill" key={row.name}>
          <Icon name="skill"/>
          <span><bdi>/{row.name}</bdi><small>{row.purpose}</small></span>
          <span className="pref-select">
            <select aria-label={row.name} data-usage={row.name} value={row.usage}
              onChange={event => submit({op:'skill', name:row.name, usage:event.target.value as Usage})}>
              <option value="auto">{t('tools.skill.modeAuto')}</option>
              <option value="manual">{t('tools.skill.modeManual')}</option>
              <option value="off">{t('tools.skill.modeOff')}</option>
            </select>
            <Icon name="down" size={15}/>
          </span>
        </label>)}
      </PreferencesSection>;
    })}
    <PreferencesSection heading={t('tools.inChat')}>
      <Toggle icon="edit" title={t('tools.suggest')} value={suggestions} note={t('tools.suggestNote')}
        disabled={false} change={on => report(!write(on))}/>
      {failed && <p className="pref-note" role="alert">{t('common.failed')}</p>}
      {!!data.skills.length && <Disclosure title={t('tools.skill.details')} icon="book"
        note={t('access.live.directory', {size:data.directoryBytes})}>
        <Shelf data={data}/>
      </Disclosure>}
      <a className="pref-row" href={href('/manage/access', { project })}>
        <Icon name="shield"/><span>{t('tools.skillAccess')}<small>{t('tools.skillNote')}</small></span>
        <span className="pref-end">{t('tools.reviewPolicy')}<Icon name="right" size={16}/></span>
      </a>
    </PreferencesSection>
    <a className="pref-related" href={href('/', { project })}>
      <Icon name="edit"/>{t('tools.compose')}<Icon name="right" size={16}/>
    </a>
  </>;
}

function Flow({row}: {row: Traffic}) {
  const t = useT();
  const blocked = row.outcome === 'blocked';
  return <div className="access-flow" data-state={blocked ? 'blocked' : 'recorded'} data-connection>
    <span className="access-source">{row.kind}</span>
    <span className="access-wire">
      <svg viewBox="0 0 100 20" preserveAspectRatio="none" aria-hidden="true">
        <path d={blocked ? 'M0 10H70' : 'M0 10H100'} stroke="currentColor"
          strokeWidth={Math.min(15, Math.max(2, Math.sqrt(row.count) * 1.4))}
          strokeDasharray={blocked ? '4 3' : undefined} vectorEffect="non-scaling-stroke"/>
      </svg>
      {blocked && <Mark kind="bad" size={18}/>}
    </span>
    <span className="access-destination"><code>{row.domain}</code><span className="small mute">{row.outcome}</span></span>
    <span>{t(blocked ? 'access.blockedCount' : 'access.attempts', {count: row.count})}</span>
  </div>;
}

export function NetworkPermissions({data, submit, busy}: Panel & {busy:boolean}) {
  const t = useT();
  const [search, enable] = useState(data.search);
  const [hosts, update] = useState(data.domains.join('\n'));
  const domains = hosts.split('\n').map(s => s.trim()).filter(Boolean);
  const total = data.connections.reduce((sum, row) => sum + row.count, 0);
  return <>
    <Disclosure icon="globe" title={t('native.network')} note={t('native.networkHint')}>
      <fieldset disabled={busy} data-policy={data.policy}>
        <div className="actions">
          <span className="chip">{t(`access.${data.policy}`)}</span>
          {data.fetch && <span className="small mute">{t('access.live.fetch')}</span>}
        </div>
        {data.policy === 'local' && <p>{t('access.localEffect')}</p>}
        {data.policy === 'any' && <p>{t('access.anyEffect')}</p>}
        {data.domains.map(domain => <div key={domain} className="actions" data-domain>
          <code>{domain}</code><Button size="s" onClick={() => submit({op:'revokeDomain', domain})}>
            {t('access.revokeHost', {host: domain})}</Button>
        </div>)}
        <label className="actions">
          <input type="checkbox" disabled={!data.openai} checked={search} onChange={e => enable(e.target.checked)}/>
          {t('access.live.search')}
        </label>
        {!data.openai && <p className="small mute">{t('native.openaiSearch')}</p>}
        <label>{t('access.live.destinations')}<textarea rows={3} value={hosts} onChange={e => update(e.target.value)}/></label>
        <p className="small mute">{t('access.live.selected')}</p>
        <Button disabled={!data.openai && !data.deepseek && !domains.length}
          onClick={() => submit({op:'selected', openai:data.openai, search:data.openai && search, domains})}>
          {t('access.live.allow')}
        </Button>
        {data.policy !== 'local' && <>
          <p className="small mute">{t('native.networkReset')}</p>
          <Button onClick={() => submit({op:'local'})}>{t('access.local')}</Button>
        </>}
        <p className="small mute">{t('access.live.unrestricted')}</p>
        <Button onClick={() => submit({op:'unrestricted'})}>{t('access.live.any')}</Button>
        <p className="small mute">{t('access.live.askRule')} {t('access.live.denyRule')}</p>
      </fieldset>
    </Disclosure>
    <Disclosure icon="clock" title={t('native.traffic')} note={t('native.history')}>
      {data.logAvailable && <p className="small mute">{t('access.live.total', {size:total})}</p>}
      {!data.logAvailable ? <p role="alert">{t('access.live.noLog')}</p> : !total ? <p>{t('access.empty')}</p> :
        data.connections.map(row => <Flow key={[row.kind,row.domain,row.outcome].join('/')} row={row}/>)}
      <p className="small mute">{t('access.live.history')}</p>
    </Disclosure>
  </>;
}

function Board({project, version, act}: {project: string; version: string; act: Act}) {
  const t = useT();
  const {snapshot, error} = useView('projectAccess', {project}, version);
  const data = snapshot?.data;
  if (!data) return <p role="status">{error ?? t('common.loading')}</p>;
  const submit: Submit = change => act({type: 'manageAccess', project, revision: data.revision, change});
  return <Skills data={data} project={project} submit={submit}/>;
}

export function Permissions({projects}: {projects: Project[]}) {
  const t = useT();
  return <Management projects={projects} title={t('nav.skills')} detail={t('access.live.manual')}>
    {(project, version, act) => <Board project={project} version={version} act={act}/>}
  </Management>;
}
