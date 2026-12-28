import { useReducer, useState } from 'react';
import { useView } from '../../backend/context';
import { Button, Mark } from '../../components/ui';
import type { AccessChange, Project, ProjectAccess, Traffic, Usage } from '../../domain/generated';
import { formatNumber, useT } from '../../i18n';
import { Decisions, Management } from './Management';
import './access.css';

type Submit = (change: AccessChange) => void;
type Panel = { data: ProjectAccess; submit: Submit };

function Shelf({data, submit}: Panel) {
  const t = useT();
  const [name, choose] = useState('');
  const skills = data.skills;
  const current = skills.find(skill => skill.name === name) ?? skills[0];
  if (!current) return <p role="status">{t('tools.skill.empty')}</p>;
  return <section className="skill-page live-skills">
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
    <p className="small mute">{t('access.live.manual')}</p>
    <table className="table" aria-label={t('tools.skill.table')}>
      <thead><tr><th>{t('tools.skill.skill')}</th><th>{t('tools.skill.when')}</th><th>{t('tools.skill.caller')}</th></tr></thead>
      <tbody>{skills.map(s => <tr key={s.name}>
        <th scope="row"><button aria-pressed={s === current} onClick={() => choose(s.name)}>/{s.name}</button></th>
        <td>{s.purpose}</td>
        <td><select aria-label={s.name} data-usage={s.name} value={s.usage}
          onChange={event => submit({op: 'skill', name: s.name, usage: event.target.value as Usage})}>
          <option value="auto">{t('tools.skill.modeAuto')}</option>
          <option value="manual">{t('tools.skill.modeManual')}</option>
          <option value="off">{t('tools.skill.modeOff')}</option>
        </select></td>
      </tr>)}</tbody>
    </table>
  </section>;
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

function Sharing({data, submit}: Panel) {
  const t = useT();
  const [openai, provider] = useState(data.openai);
  const [search, enable] = useState(data.search);
  const [hosts, update] = useState(data.domains.join('\n'));
  const domains = hosts.split('\n').map(s => s.trim()).filter(Boolean);
  const total = data.connections.reduce((sum, row) => sum + row.count, 0);
  return <>
    <section className="card knowledge-record" data-policy={data.policy}>
      <div className="actions">
        <h2 className="h2">{t('access.policy')}</h2>
        <span className="chip">{t(`access.${data.policy}`)}</span>
        {data.policy !== 'local' && <Button onClick={() => submit({op: 'local'})}>{t('access.local')}</Button>}
      </div>
      {data.policy === 'local' && <p>{t('access.localEffect')}</p>}
      {data.policy === 'any' && <p>{t('access.anyEffect')}</p>}
      {data.openai && <div className="actions">
        <b>OpenAI</b>{data.search && <span className="chip">{t('access.live.search')}</span>}
        <Button size="s" onClick={() => submit({op: 'revokeProvider'})}>{t('access.revokeHost', {host: 'OpenAI'})}</Button>
      </div>}
      {data.fetch && <p>{t('access.live.fetch')}</p>}
      {data.domains.map(domain => <div key={domain} className="actions" data-domain>
        <code>{domain}</code><Button size="s" onClick={() => submit({op: 'revokeDomain', domain})}>
          {t('access.revokeHost', {host: domain})}</Button>
      </div>)}
      <div className="service-form">
        <section>
          <h3>{t('access.listed')}</h3>
          <p className="small mute">{t('access.live.selected')}</p>
          <label><input type="checkbox" checked={openai} onChange={e => {provider(e.target.checked); if (!e.target.checked) enable(false);}}/>
            {t('access.live.provider')}</label>
          <label><input type="checkbox" disabled={!openai} checked={search} onChange={e => enable(e.target.checked)}/>
            {t('access.live.search')}</label>
          <label>{t('access.live.destinations')}<textarea rows={3} value={hosts} onChange={e => update(e.target.value)}/></label>
          <Button disabled={!openai && !domains.length}
            onClick={() => submit({op: 'selected', openai, search, domains})}>{t('access.live.allow')}</Button>
        </section>
        <section>
          <h3>{t('access.any')}</h3>
          <p className="small mute">{t('access.live.unrestricted')}</p>
          <Button onClick={() => submit({op: 'unrestricted'})}>{t('access.live.any')}</Button>
        </section>
      </div>
    </section>
    <figure className="access-map card">
      <div className="actions"><h2 className="h2">{t('access.live.log')}</h2>
        {data.logAvailable && <span className="chip">{t('access.live.total', {size: total})}</span>}</div>
      {!data.logAvailable ? <p role="alert">{t('access.live.noLog')}</p> : !total ? <p>{t('access.empty')}</p> :
        data.connections.map(row => <Flow key={[row.kind, row.domain, row.outcome].join('/')} row={row}/>)}
      <figcaption className="mute small">{t('access.live.history')}</figcaption>
    </figure>
    <section>
      <h2 className="h2">{t('access.project')}</h2>
      <p className="small mute">{t('access.everyone')}</p>
      <div className="access-rules">
        <div><h3><Mark kind="ok"/> {t('access.live.direct')}</h3><p>{t('access.live.allowedRule')}</p></div>
        <div><h3><Mark kind="ask"/> {t('access.live.ask')}</h3><p>{t('access.live.askRule')}</p></div>
        <div><h3><Mark kind="bad"/> {t('access.live.blocked')}</h3><p>{t('access.live.denyRule')}</p></div>
      </div>
    </section>
  </>;
}

function Board({project, skills}: {project: string; skills: boolean}) {
  const t = useT();
  const [tick, refresh] = useReducer(n => n + 1, 0);
  const {snapshot, error} = useView('projectAccess', {project}, String(tick));
  return <Decisions project={project} refresh={refresh}>{act => {
    if (!snapshot) return <p role="status">{error ?? t('common.loading')}</p>;
    const data = snapshot.data;
    const submit: Submit = change => act({type: 'manageAccess', project, revision: data.revision, change});
    return skills ? <Shelf data={data} submit={submit}/> : <Sharing key={data.revision} data={data} submit={submit}/>;
  }}</Decisions>;
}

export function Permissions({projects, skills}: {projects: Project[]; skills: boolean}) {
  const t = useT();
  return <Management projects={projects} title={t(skills ? 'nav.skills' : 'nav.access')}>
    {project => <Board key={project} project={project} skills={skills}/>}
  </Management>;
}
