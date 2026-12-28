import { useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import { Button, Icon, Options } from '../../components/ui';
import type { Skill, Usage } from '../../domain/access';
import type { Result } from '../../backend/contract';
import { formatNumber, refusalText, useT } from '../../i18n';
import './access.css';

const origins = ['builtin', 'user', 'project'] as const;
const modes = [
  { key: 'auto', title: 'tools.skill.modeAuto' },
  { key: 'manual', title: 'tools.skill.modeManual' },
  { key: 'off', title: 'tools.skill.modeOff' },
] as const;

function NewSkill({ done }: { done: (name?: string) => void }) {
  const t = useT();
  const backend = useBackend();
  const [error, setError] = useState<Result>();
  return <form className="aside scroll skill-detail" aria-label={t('tools.skill.new')} onSubmit={async event => {
    event.preventDefault();
    const values = new FormData(event.currentTarget);
    const name = String(values.get('name')).trim();
    const result = await backend.act({
      type: 'access', op: 'create', name,
      purpose: String(values.get('purpose')), instructions: String(values.get('instructions')),
    });
    if (result.kind === 'done') done(name);
    else setError(result);
  }}>
    <h2 className="h2">{t('tools.skill.new')}</h2>
    <label>{t('tools.skill.name')}<input autoFocus name="name" required pattern="[a-z][a-z0-9\-]*" maxLength={30} placeholder={t('tools.skill.placeholder')}/></label>
    <p className="mute small">{t('tools.skill.nameHint')}</p>
    <label>{t('tools.skill.purpose')}<input name="purpose" maxLength={80} required/></label>
    <label>{t('tools.skill.steps')}<textarea name="instructions" rows={6} maxLength={1500} required/></label>
    <p className="mute">{t('tools.skill.effect')}</p>
    {error && <p role="alert" className="c-bad">{error.kind === 'refused' ? refusalText(t, error.reason) : t('tools.skill.retry')}</p>}
    <div className="actions"><Button type="submit" variant="primary">{t('tools.skill.save')}</Button><Button onClick={() => done()}>{t('tools.cancel')}</Button></div>
  </form>;
}

function SkillDetail({ skill }: { skill: Skill }) {
  const t = useT();
  const backend = useBackend();
  const [notice, setNotice] = useState<Result>();
  const [show, setShow] = useState(false);
  async function update(usage: Usage) {
    setNotice(await backend.act({ type: 'access', op: 'usage', name: skill.name, usage }));
  }
  return <aside className="aside scroll skill-detail" aria-label={t('tools.skill.details')}>
    <div>
      <div className="actions small mute">
        <Icon name="book" size={16}/><span className="grow">{t(`tools.skill.${skill.origin}`)}</span>
        {t('tools.skill.full', { count: skill.tokens })}
      </div>
      <h2>{skill.name}</h2>
      <p className="mute">{skill.instructions}</p>
    </div>
    <div><h3 className="label">{t('tools.skill.path')}</h3><code>{skill.path}</code><p className="small mute">{skill.added}</p></div>
    {skill.script && <div><h3 className="label">{t('tools.skill.script')}</h3>
      <div className="actions"><span className="c-ok"><Icon name="shieldok" size={16}/></span>
        <code>{skill.script}</code><span className="small mute">{t('tools.skill.sandbox')}</span></div>
    </div>}
    {skill.wants && <div className="card gold">
      <h3>{t('tools.skill.requested')}</h3>
      <code>{skill.wants}</code>
      <p className="mute small">{t('tools.skill.permissionHint')}</p>
    </div>}
    <div>
      <h3 className="label">{t('tools.skill.mode')}</h3>
      <Options label={t('tools.skill.mode')} value={skill.usage}
        options={modes.map(({ key, title }) => ({ key, title: t(title) }))} onChange={update}/>
      <p className="small mute" role="status">
        {notice && (notice.kind === 'refused' ? refusalText(t, notice.reason) : t(notice.kind === 'done' ? 'tools.skill.updated' : 'tools.skill.stale'))}
      </p>
    </div>
    <div className="skill-more">
      {show && <pre className="mono">{'# ' + skill.name + '\n\n' + skill.purpose + '\n\n' + skill.instructions}</pre>}
      <Button aria-expanded={show} onClick={() => setShow(!show)}>{t(show ? 'tools.skill.hide' : 'tools.skill.show')}</Button>
    </div>
  </aside>;
}

export function Skills({ scene }: { scene?: string }) {
  const t = useT();
  const { snapshot, error } = useView('access', { scene });
  const [chosen, choose] = useState('');
  const [writing, write] = useState(false);
  if (!snapshot) return <main className="state-page" role="status">{error ?? t('common.loading')}</main>;
  const { skills, directoryTokens } = snapshot.data;
  const selected = skills.find(skill => skill.name === chosen) ?? skills.at(-1);
  if (!selected) return <main className="state-page"><Icon name="book" size={30}/><h1 className="h2">{t('tools.skill.empty')}</h1><p>{t('tools.skill.emptyHint')}</p></main>;
  function pick(name?: string) {
    if (name) choose(name);
    write(false);
  }
  const total = skills.reduce((sum, s) => sum + s.tokens, 0);
  return <main className="with-aside skill-page">
    <section className="page scroll">
      <header className="page-head">
        <h1>{t('tools.skill.summary', { count: skills.length })}</h1>
        <p>{t('tools.skill.intro')}</p>
        <Button className="end" onClick={() => write(true)}>{t('tools.skill.write')}</Button>
      </header>
      <figure className="skill-shelf">
        <div className="skill-books">
          <div className="skill-directory"><span>{t('tools.skill.directory', { tokens: directoryTokens })}</span></div>
          {origins.map(origin => {
            const group = skills.filter(s => s.origin === origin);
            if (!group.length) return null;
            return <div key={origin} data-origin={origin} style={{ flexGrow: group.reduce((sum, s) => sum + s.tokens, 0) }}>
              {group.map(skill =>
                <button key={skill.name} style={{ flexGrow: skill.tokens }} onClick={() => pick(skill.name)}
                  aria-pressed={selected === skill && !writing}>
                  <b>{skill.name}</b><span>{formatNumber(skill.tokens)}<span className="sr"> {t('tools.skill.unit', { count: skill.tokens })}</span></span>
                </button>)}
              <span>{t(`tools.skill.${origin}`)}</span>
            </div>;
          })}
        </div>
        <figcaption className="small mute">{t('tools.skill.shelf', { count: total })}</figcaption>
      </figure>
      <table className="table" aria-label={t('tools.skill.table')}>
        <thead><tr><th>{t('tools.skill.skill')}</th><th>{t('tools.skill.when')}</th><th>{t('tools.skill.caller')}</th><th>{t('tools.skill.last')}</th></tr></thead>
        <tbody>{skills.map(skill =>
          <tr key={skill.name}><th scope="row">
            <button className="mono" aria-pressed={selected === skill && !writing} onClick={() => pick(skill.name)}>{skill.name}</button>
          </th><td>{skill.purpose}</td><td>{t(`tools.skill.${skill.usage}`)}</td><td>{skill.last}</td></tr>)}</tbody>
      </table>
    </section>
    {writing ? <NewSkill done={pick}/> : <SkillDetail key={selected.name} skill={selected}/>}
  </main>;
}
