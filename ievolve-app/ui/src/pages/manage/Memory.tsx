import { useRef, useState, type KeyboardEvent } from 'react';
import { useBackend, useView } from '../../backend/context';
import { Button, ChoiceMenu, Icon, Mark } from '../../components/ui';
import type { MemoryAction, MemoryData, MemoryDraft, MemoryRecord } from '../../domain/memory';
import './memory.css';

type Change = (action: MemoryAction, notice: string) => Promise<boolean>;

function Proposal({ draft, project, change }: { draft: MemoryDraft; project: string; change: Change }) {
  const [mode, set] = useState<'read' | 'edit' | 'remember' | 'dismiss'>('read');
  const [text, edit] = useState(draft.text);
  const id = draft.id;
  return <article className="memory-proposal card gold">
    {mode === 'edit' ? <textarea autoFocus aria-label="建议内容" value={text} rows={3} onChange={e => edit(e.target.value)}/> :
      <h2>{text}</h2>}
    <p className="small mute grow">{mode === 'dismiss' ? '将丢弃这条建议，不会影响已有记忆。' :
      mode === 'read' ? draft.why : '确认后会加入当前项目的记忆，以后可自动带入任务。'}</p>
    <div className="actions">
      {mode === 'read' ? <>
        <Button size="s" variant="primary" onClick={() => set('remember')}>记下</Button>
        <Button size="s" onClick={() => set('edit')}>改一下</Button>
        <Button size="s" onClick={() => set('dismiss')}>不要</Button>
      </> : <>
        <Button size="s" onClick={() => { set('read'); edit(draft.text); }}>取消</Button>
        {mode === 'dismiss'
          ? <Button size="s" variant="danger" onClick={() => change({ type: 'memory', project, op: 'dismiss', id }, '已丢弃建议')}>确认丢弃</Button>
          : <Button size="s" variant="primary" disabled={!text.trim()} onClick={() => change({ type: 'memory', project, op: 'remember', text, id }, '已加入项目记忆')}>确认记下</Button>}
      </>}
    </div>
  </article>;
}

type MapProps = { records: MemoryRecord[]; item: MemoryRecord; select: (id: string) => void };

function Waterline({ records, item, select }: MapProps) {
  const plot = useRef<SVGSVGElement>(null);
  const topics = new Map<string, number>();
  for (const r of records) topics.set(r.topic, (topics.get(r.topic) ?? 0) + 1);
  const surface = records.filter(r => !r.depth || r.pinned).length;
  const navigate = (e: KeyboardEvent<SVGElement>, i: number) => {
    const positions: Record<string, number> = {
      Home: 0, End: records.length - 1, ArrowRight: i + 1, ArrowDown: i + 1, ArrowLeft: i - 1, ArrowUp: i - 1,
    };
    const next = positions[e.key];
    if (next === undefined) return;
    e.preventDefault();
    const index = (next + records.length) % records.length;
    select(records[index]!.id);
    plot.current?.querySelectorAll<SVGGElement>('[role="radio"]')[index]?.focus();
  };
  return <div className="memory-water card">
    <div className="memory-plot">
      <div className="memory-below small"><span>水面，{surface} 条</span>水下 {records.length - surface} 条，碰到线索会浮上来</div>
      <svg ref={plot} width="100%" height="100%" role="radiogroup" aria-label="记忆水位图，方向键选择记忆">
        {records.map((r, i) => {
          const active = item.id === r.id;
          const depth = r.pinned ? 0 : r.depth;
          const x = r.x + '%';
          const y = (r.pinned && r.depth ? 4 + r.y % 23 : r.y) + '%';
          const description = depth ? '水下第 ' + depth + ' 层' : '水面以上';
          return <g key={r.id} role="radio" tabIndex={active ? 0 : -1} aria-checked={active}
            aria-label={[r.label, r.topic, r.text, description, r.pinned && '已置顶'].filter(Boolean).join('，')}
            onClick={() => select(r.id)} onKeyDown={e => navigate(e, i)}>
            <title>{r.text}</title>
            <circle cx={x} cy={y} r="10" fill="transparent"/>
            <circle cx={x} cy={y} r={active ? 8 : depth ? 5 : 6} fill={'var(--' + (depth ? 'w' + depth : 'sun') + ')'}/>
            {active && <circle className="memory-ring" cx={x} cy={y} r="14" fill="none" stroke="var(--sun)" strokeWidth="2"/>}
            {r.pinned && <circle cx={x} cy={y} r="3" fill="var(--panel)"/>}
            {r.label && <text x={x} y={y} dx={r.x > 85 ? -13 : 13} dy="5" textAnchor={r.x > 85 ? 'end' : 'start'}>{r.label}</text>}
          </g>;
        })}
      </svg>
    </div>
    <div className="memory-topics small mute">{[...topics].map(([name, count]) => <span key={name}>{name} {count}</span>)}</div>
  </div>;
}

function Detail({ item, project, change }: { item: MemoryRecord; project: string; change: Change }) {
  const [mode, set] = useState<'read' | 'edit' | 'delete' | 'pin'>('read');
  const [text, edit] = useState(item.text);
  const id = item.id;
  const cancel = () => { set('read'); edit(item.text); };
  const pin = item.pinned ? '取消置顶' : '置顶';
  async function submit() {
    let done = false;
    if (mode === 'edit') done = await change({ type: 'memory', op: 'edit', project, id, text }, '已保存修改');
    if (mode === 'pin') done = await change({ type: 'memory', op: 'pin', project, id, pinned: !item.pinned }, '已' + pin);
    if (mode === 'delete') done = await change({ type: 'memory', op: 'delete', project, id, confirmed: true }, '已永久删除这条记忆和来历');
    if (done) set('read');
  }
  return <aside className="aside scroll memory-detail" aria-label="记忆详情" onKeyDown={e => {
    if (e.key === 'Escape' && !e.nativeEvent.isComposing) cancel();
  }}>
    <section>
      <div className="label"><Mark kind="mem"/>{item.topic}{item.pinned && <Icon name="pin" size={15}/>}<code>{id}</code></div>
      <h2>{item.text}</h2>
    </section>
    <section>
      <h3 className="label">怎么知道的</h3>
      <blockquote className="card gold">{item.source}</blockquote>
    </section>
    <section>
      <h3 className="label">来历</h3>
      <ol>{item.history.map((event, i) => <li key={i}><Mark kind={event.mark} size={15}/><span className="grow">{event.text}</span><span className="mute">{event.when}</span></li>)}</ol>
    </section>
    <section><h3 className="label">什么时候不适用</h3>{item.except}</section>
    <section><h3 className="label">碰到这些就会想起来</h3>
      <div className="actions">{item.cues.map(c => <code className="chip" key={c}>{c}</code>)}</div>
    </section>
    <section><h3 className="label">用之前先看</h3><div className="actions"><Mark kind="ok" size={15}/>{item.verify}</div></section>
    <p className="small mute"><Icon name={item.external ? 'globe' : 'lock'} size={16}/>{item.external ? '能发给外部模型，是你打开的' : '只留在本机'}</p>
    {mode === 'read' ? <div className="actions">
      <Button onClick={() => set('edit')}>编辑记忆</Button>
      <Button onClick={() => set('pin')}>{pin}</Button>
      <Button variant="danger" onClick={() => set('delete')}>删干净</Button>
    </div> : <section className="memory-confirm">
      {mode === 'edit' && <textarea aria-label="记忆内容" autoFocus rows={3} value={text} onChange={e => edit(e.target.value)}/>}
      <p>{mode === 'edit' ? '保存后本项目使用新内容，原内容保留在来历中。' :
        mode === 'delete' ? '将永久删除本项目的这条记忆和来历，以后不会再想起，无法撤销。' :
          item.pinned ? '取消后，只在任务相关时想起。' : '置顶后，当前项目的新任务都会带上这条记忆。'}</p>
      <div className="actions">
        <Button autoFocus={mode !== 'edit'} onClick={cancel}>取消</Button>
        <Button disabled={mode === 'edit' && !text.trim()} variant={mode === 'delete' ? 'danger' : 'primary'} onClick={submit}>
          {mode === 'delete' ? '永久删除' : mode === 'edit' ? '保存修改' : '确认' + pin}
        </Button>
      </div>
    </section>}
  </aside>;
}

function ProjectMemories({ data }: { data: MemoryData }) {
  const { project, projects, drafts, records } = data;
  const backend = useBackend();
  const [id, select] = useState<string>();
  const [notice, report] = useState('');
  const [dismiss, confirm] = useState(false);
  const [pending, wait] = useState(false);
  const item = records.find(r => r.id === id) ?? records[0];
  const change: Change = async (action, success) => {
    if (pending) return false;
    wait(true);
    try {
      const result = await backend.act(action);
      if (result.kind !== 'done') {
        report(result.kind === 'refused' ? result.reason : '这条记忆已经变化，请重新选择。');
        return false;
      }
      report(success);
      if (action.op === 'remember') select(action.id);
      return true;
    } catch {
      report('操作失败，请重试。');
      return false;
    } finally {
      wait(false);
    }
  };
  return <main className="with-aside memory-page" aria-busy={pending}>
    <div className="page scroll">
      <header className="page-head">
        <h1>{drafts.length ? '昨晚整理出 ' + drafts.length + ' 条' : '项目记忆'}</h1>
        {drafts.length > 0 && <p className="small">你点头才算数，30 天没处理就作废</p>}
        <ChoiceMenu label={'记忆项目，' + project} options={projects.map(key => ({ key, name: key }))} value={project} placement="down" align="right"
          onChange={name => change({ type: 'memory', op: 'project', project: name }, '')}/>
        {drafts.length > 0 && <Button onClick={() => confirm(!dismiss)}><Icon name="undo" size={16}/>这批都不要</Button>}
      </header>
      {dismiss && drafts.length > 0 && <div className="actions">将丢弃本批全部建议，已有记忆不变。
        <Button onClick={() => confirm(false)}>取消</Button>
        <Button variant="danger" onClick={() => change({ type: 'memory', project, op: 'dismiss' }, '已丢弃本批建议')}>确认全部丢弃</Button>
      </div>}
      {drafts.length > 0 && <div className="memory-proposals">{drafts.map(draft =>
        <Proposal key={draft.id} draft={draft} project={project} change={change}/>)}</div>}
      {notice && <p role="status" className="small">{notice}</p>}
      {item ? <>
        <div className="actions"><h2 className="h2">水面以上，开工时自动带上</h2><span className="small mute">越常用、和手上的事越像，浮得越高</span></div>
        <Waterline records={records} item={item} select={select}/>
      </> : <div className="state-page"><Icon name="memory" size={30}/><h2 className="h2">这个项目还没有记忆</h2><p>确认整理建议后，记忆会出现在这里。</p></div>}
    </div>
    {item && <Detail key={item.id} item={item} project={project} change={change}/>}
  </main>;
}

export function Memory({ scene }: { scene?: string }) {
  const { snapshot, error } = useView('memory', { scene });
  if (!snapshot) return <main className="state-page">{error || '正在加载…'}</main>;
  return <ProjectMemories key={snapshot.data.project} data={snapshot.data}/>;
}
