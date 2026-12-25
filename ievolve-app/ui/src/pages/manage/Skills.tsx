import { useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import { Button, Icon, Options } from '../../components/ui';
import type { Skill, Usage } from '../../domain/access';
import './access.css';

const origins = { builtin: '内置', user: '你写的', project: '仓库带的' };
const modes = [
  { key: 'auto', title: '它自己判断要不要用' },
  { key: 'manual', title: '只有我叫的时候' },
  { key: 'off', title: '不用，开工时也不带' },
] as const;
const callers = { auto: '自动', manual: '只有你叫的时候', off: '停用' };
const count = new Intl.NumberFormat('zh-CN');

function NewSkill({ done }: { done: (name?: string) => void }) {
  const backend = useBackend();
  const [error, setError] = useState('');
  return <form className="aside scroll skill-detail" aria-label="新建技能" onSubmit={async event => {
    event.preventDefault();
    const values = new FormData(event.currentTarget);
    const name = String(values.get('name')).trim();
    const result = await backend.act({
      type: 'access', op: 'create', name,
      purpose: String(values.get('purpose')), instructions: String(values.get('instructions')),
    });
    if (result.kind === 'done') done(name);
    else setError(result.kind === 'refused' ? result.reason : '请重试');
  }}>
    <h2 className="h2">新建技能</h2>
    <label>名称<input autoFocus name="name" required pattern="[a-z][a-z0-9\-]*" maxLength={30} placeholder="例如 check-docs"/></label>
    <p className="mute small">用小写字母开头，可以带数字和短横线。</p>
    <label>用途<input name="purpose" maxLength={80} required/></label>
    <label>步骤<textarea name="instructions" rows={6} maxLength={1500} required/></label>
    <p className="mute">仅在本次示例中保存，只有你调用时才使用，不会写入文件或授予权限。</p>
    {error && <p role="alert" className="c-bad">{error}</p>}
    <div className="actions"><Button type="submit" variant="primary">保存技能</Button><Button onClick={() => done()}>取消</Button></div>
  </form>;
}

function SkillDetail({ skill }: { skill: Skill }) {
  const backend = useBackend();
  const [notice, setNotice] = useState('');
  const [show, setShow] = useState(false);
  async function update(usage: Usage) {
    const result = await backend.act({ type: 'access', op: 'usage', name: skill.name, usage });
    setNotice(result.kind === 'done' ? '已更新，仅影响本次示例。' : result.kind === 'refused' ? result.reason : '技能已变化，请重试');
  }
  return <aside className="aside scroll skill-detail" aria-label="技能详情">
    <div>
      <div className="actions small mute"><Icon name="book" size={16}/><span className="grow">{origins[skill.origin]}</span>全文 {count.format(skill.tokens)} token</div>
      <h2>{skill.name}</h2>
      <p className="mute">{skill.instructions}</p>
    </div>
    <div><h3 className="label">放在哪</h3><code>{skill.path}</code><p className="small mute">{skill.added}</p></div>
    {skill.script && <div><h3 className="label">带着的脚本</h3>
      <div className="actions"><span className="c-ok"><Icon name="shieldok" size={16}/></span>
        <code>{skill.script}</code><span className="small mute">只在沙箱里跑</span></div>
    </div>}
    {skill.wants && <div className="card gold">
      <h3>它写了想要的权限，不算数</h3>
      <code>{skill.wants}</code>
      <p className="mute small">能不能跑，还是看你给的授权</p>
    </div>}
    <div>
      <h3 className="label">什么时候用它</h3>
      <Options label="什么时候用它" value={skill.usage} options={modes} onChange={update}/>
      <p className="small mute" role="status">{notice}</p>
    </div>
    <div className="skill-more">
      {show && <pre className="mono">{'# ' + skill.name + '\n\n' + skill.purpose + '\n\n' + skill.instructions}</pre>}
      <Button aria-expanded={show} onClick={() => setShow(!show)}>{show ? '收起示例' : '查看示例内容'}</Button>
    </div>
  </aside>;
}

export function Skills({ scene }: { scene?: string }) {
  const { snapshot, error } = useView('access', { scene });
  const [chosen, choose] = useState('');
  const [writing, write] = useState(false);
  if (!snapshot) return <main className="state-page" role="status">{error ?? '正在加载…'}</main>;
  const { skills, directoryTokens } = snapshot.data;
  const selected = skills.find(skill => skill.name === chosen) ?? skills.at(-1);
  if (!selected) return <main className="state-page"><Icon name="book" size={30}/><h1 className="h2">还没有技能</h1><p>这里会列出可用的技能和调用方式。</p></main>;
  function pick(name?: string) {
    if (name) choose(name);
    write(false);
  }
  const total = skills.reduce((sum, s) => sum + s.tokens, 0);
  return <main className="with-aside skill-page">
    <section className="page scroll">
      <header className="page-head">
        <h1>{skills.length} 个技能，开工时只带目录</h1>
        <p>用到哪个，才读哪个的全文</p>
        <Button className="end" onClick={() => write(true)}>写一个新的</Button>
      </header>
      <figure className="skill-shelf">
        <div className="skill-books">
          <div className="skill-directory"><span>目录 {directoryTokens}</span></div>
          {(Object.keys(origins) as Skill['origin'][]).map(origin => {
            const group = skills.filter(s => s.origin === origin);
            if (!group.length) return null;
            return <div key={origin} data-origin={origin} style={{ flexGrow: group.reduce((sum, s) => sum + s.tokens, 0) }}>
              {group.map(skill =>
                <button key={skill.name} style={{ flexGrow: skill.tokens }} onClick={() => pick(skill.name)}
                  aria-pressed={selected === skill && !writing} aria-label={skill.name + '，全文 ' + skill.tokens + ' token'}>
                  <b>{skill.name}</b><span>{count.format(skill.tokens)}</span>
                </button>)}
              <span>{origins[origin]}</span>
            </div>;
          })}
        </div>
        <figcaption className="small mute">越厚，全文越长，数字是 token 数。目录只带启用的技能名称和用途，全文合计约 {count.format(total)} token。</figcaption>
      </figure>
      <table className="table" aria-label="技能目录">
        <thead><tr><th>技能</th><th>什么时候用</th><th>谁来叫</th><th>上次用</th></tr></thead>
        <tbody>{skills.map(skill =>
          <tr key={skill.name}><th scope="row">
            <button className="mono" aria-pressed={selected === skill && !writing} onClick={() => pick(skill.name)}>{skill.name}</button>
          </th><td>{skill.purpose}</td><td>{callers[skill.usage]}</td><td>{skill.last}</td></tr>)}</tbody>
      </table>
    </section>
    {writing ? <NewSkill done={pick}/> : <SkillDetail key={selected.name} skill={selected}/>}
  </main>;
}
