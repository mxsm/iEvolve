import { memo, useRef, useState, type KeyboardEvent } from 'react';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { Button, ChoiceMenu, Icon, Mark } from '../../components/ui';
import type { MemoryAction, MemoryData, MemoryDraft, MemoryRecord } from '../../domain/memory';
import { formatNumber, refusalText, useT } from '../../i18n';
import './memory.css';

type Success = 'memory.saved' | 'memory.pinDone' | 'memory.unpinDone' | 'memory.deleted'
  | 'memory.remembered' | 'memory.discarded' | 'memory.allDiscarded';
type Change = (action: MemoryAction, notice?: Success) => Promise<boolean>;

function Proposal({ draft, project, change }: { draft: MemoryDraft; project: string; change: Change }) {
  const t = useT();
  const [mode, set] = useState<'read' | 'edit' | 'remember' | 'dismiss'>('read');
  const [edited, edit] = useState<string>();
  const text = edited ?? draft.text;
  const id = draft.id;
  return <article className="memory-proposal card gold">
    {mode === 'edit' ? <textarea autoFocus aria-label={t('memory.suggestion')} value={text} rows={3} onChange={e => edit(e.target.value)}/> :
      <h2>{text}</h2>}
    <p className="small mute grow">{mode === 'dismiss' ? t('memory.discardEffect') :
      mode === 'read' ? draft.why : t('memory.rememberEffect')}</p>
    <div className="actions">
      {mode === 'read' ? <>
        <Button size="s" variant="primary" onClick={() => set('remember')}>{t('memory.remember')}</Button>
        <Button size="s" onClick={() => set('edit')}>{t('memory.edit')}</Button>
        <Button size="s" onClick={() => set('dismiss')}>{t('memory.discard')}</Button>
      </> : <>
        <Button size="s" onClick={() => { set('read'); edit(undefined); }}>{t('memory.cancel')}</Button>
        {mode === 'dismiss'
          ? <Button size="s" variant="danger" onClick={() => change({ type: 'memory', project, op: 'dismiss', id }, 'memory.discarded')}>{t('memory.confirmDiscard')}</Button>
          : <Button size="s" variant="primary" disabled={!text.trim()} onClick={() => change({
            type: 'memory', project, op: 'remember', text, id, asSuggested: edited === undefined,
          }, 'memory.remembered')}>{t('memory.confirmRemember')}</Button>}
      </>}
    </div>
  </article>;
}

type MapProps = { records: MemoryRecord[]; item: MemoryRecord; select: (id: string) => void };

function position(record: MemoryRecord) {
  return (record.pinned && record.depth ? 4 + record.y % 23 : record.y) + '%';
}

const Waterline = memo(function Waterline({ records, item, select }: MapProps) {
  const t = useT();
  const plot = useRef<SVGSVGElement>(null);
  const topics = new Map<string, number>();
  const levels = new Map([[0, t('memory.above')]]);
  const pinned = t('memory.pinned');
  const separator = t('memory.separator');
  let surface = 0;
  const labels: MemoryRecord[] = [];
  for (const r of records) {
    topics.set(r.topic, (topics.get(r.topic) ?? 0) + 1);
    if (!levels.has(r.depth)) levels.set(r.depth, t('memory.depth', { level: r.depth }));
    if (!r.depth || r.pinned) surface++;
    if (r.label) labels.push(r);
  }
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
      <div className="memory-below small"><span>{t('memory.surface', { count: surface })}</span>{t('memory.below', { count: records.length - surface })}</div>
      <svg ref={plot} width="100%" height="100%" role="radiogroup" aria-label={t('memory.chart')}>
        <g className="memory-waterline" aria-hidden="true" pointerEvents="none">
          <rect y="36.5%" width="100%" height="63.5%" fill="var(--dock)"/>
          <rect y="36.5%" width="100%" height="2" fill="var(--w2)"/>
        </g>
        {records.map((r, i) => {
          const active = item.id === r.id;
          const depth = r.pinned ? 0 : r.depth;
          const radius = active ? 8 : depth ? 5 : 6;
          const x = r.x + '%';
          const y = position(r);
          return <g key={r.id} role="radio" tabIndex={active ? 0 : -1} aria-checked={active}
            aria-label={[r.label, r.topic, r.text, levels.get(depth), r.pinned && pinned].filter(Boolean).join(separator)}
            onClick={() => select(r.id)} onKeyDown={e => navigate(e, i)}>
            <title>{r.text}</title>
            {/* Keep a 20px hit target without a second SVG element per record. */}
            <circle cx={x} cy={y} r={radius} stroke="transparent" strokeWidth={2 * (10 - radius)}
              fill={'var(--' + (depth ? 'w' + depth : 'sun') + ')'}/>
            {active && <circle className="memory-ring" cx={x} cy={y} r="14" fill="none" stroke="var(--sun)" strokeWidth="2"/>}
            {r.pinned && <circle cx={x} cy={y} r="3" fill="var(--panel)"/>}
          </g>;
        })}
        {labels.map(r => <text key={r.id} x={r.x + '%'} y={position(r)} dx={r.x > 85 ? -13 : 13} dy="5"
          textAnchor={r.x > 85 ? 'end' : 'start'} aria-hidden="true" data-current={r.id === item.id}
          onClick={() => select(r.id)}>{r.label}</text>)}
      </svg>
    </div>
    <div className="memory-topics small mute">{[...topics].map(([name, count]) => <span key={name}>{name} {formatNumber(count)}</span>)}</div>
  </div>;
});

function Detail({ item, project, change }: { item: MemoryRecord; project: string; change: Change }) {
  const t = useT();
  const [mode, set] = useState<'read' | 'edit' | 'delete' | 'pin'>('read');
  const [edited, edit] = useState<string>();
  const text = edited ?? item.text;
  const id = item.id;
  const cancel = () => { set('read'); edit(undefined); };
  async function submit() {
    let done = false;
    if (mode === 'edit') done = await change({ type: 'memory', op: 'edit', project, id, text }, 'memory.saved');
    if (mode === 'pin') done = await change({ type: 'memory', op: 'pin', project, id, pinned: !item.pinned }, item.pinned ? 'memory.unpinDone' : 'memory.pinDone');
    if (mode === 'delete') done = await change({ type: 'memory', op: 'delete', project, id, confirmed: true }, 'memory.deleted');
    if (done) cancel();
  }
  return <aside className="aside scroll memory-detail" aria-label={t('memory.details')} onKeyDown={e => {
    if (e.key === 'Escape' && !e.nativeEvent.isComposing) cancel();
  }}>
    <section>
      <div className="label"><Mark kind="mem"/>{item.topic}{item.pinned && <Icon name="pin" size={15}/>}<code>{id}</code></div>
      <h2>{item.text}</h2>
    </section>
    <section>
      <h3 className="label">{t('memory.source')}</h3>
      <blockquote className="card gold">{item.source}</blockquote>
    </section>
    <section>
      <h3 className="label">{t('memory.history')}</h3>
      <ol>{item.history.map((event, i) => <li key={i}><Mark kind={event.mark} size={15}/><span className="grow">{event.text}</span><span className="mute">{event.when}</span></li>)}</ol>
    </section>
    <section><h3 className="label">{t('memory.exceptions')}</h3>{item.except}</section>
    <section><h3 className="label">{t('memory.cues')}</h3>
      <div className="actions">{item.cues.map(c => <code className="chip" key={c}>{c}</code>)}</div>
    </section>
    <section><h3 className="label">{t('memory.verify')}</h3><div className="actions"><Mark kind="ok" size={15}/>{item.verify}</div></section>
    <p className="small mute"><Icon name={item.external ? 'globe' : 'lock'} size={16}/>{t(item.external ? 'memory.external' : 'memory.local')}</p>
    {mode === 'read' ? <div className="actions">
      <Button onClick={() => set('edit')}>{t('memory.editMemory')}</Button>
      <Button onClick={() => set('pin')}>{t(item.pinned ? 'memory.unpin' : 'memory.pin')}</Button>
      <Button variant="danger" onClick={() => set('delete')}>{t('memory.delete')}</Button>
    </div> : <section className="memory-confirm">
      {mode === 'edit' && <textarea aria-label={t('memory.text')} autoFocus rows={3} value={text} onChange={e => edit(e.target.value)}/>}
      <p>{t(mode === 'edit' ? 'memory.editEffect' : mode === 'delete' ? 'memory.deleteEffect' :
        item.pinned ? 'memory.unpinEffect' : 'memory.pinEffect')}</p>
      <div className="actions">
        <Button autoFocus={mode !== 'edit'} onClick={cancel}>{t('memory.cancel')}</Button>
        <Button disabled={mode === 'edit' && !text.trim()} variant={mode === 'delete' ? 'danger' : 'primary'} onClick={submit}>
          {t(mode === 'delete' ? 'memory.confirmDelete' : mode === 'edit' ? 'memory.save' :
            item.pinned ? 'memory.confirmUnpin' : 'memory.confirmPin')}
        </Button>
      </div>
    </section>}
  </aside>;
}

function ProjectMemories({ data }: { data: MemoryData }) {
  const { project, projects, drafts, records } = data;
  const t = useT();
  const backend = useBackend();
  const [id, select] = useState<string>();
  const [notice, report] = useState<Success | 'memory.stale' | 'memory.failed' | Refused>();
  const [dismiss, confirm] = useState(false);
  const [pending, wait] = useState(false);
  const item = records.find(r => r.id === id) ?? records[0];
  const change: Change = async (action, success) => {
    if (pending) return false;
    wait(true);
    try {
      const result = await backend.act(action);
      if (result.kind !== 'done') {
        report(result.kind === 'refused' ? result : 'memory.stale');
        return false;
      }
      report(success);
      if (action.op === 'remember') select(action.id);
      return true;
    } catch {
      report('memory.failed');
      return false;
    } finally {
      wait(false);
    }
  };
  return <main className="with-aside memory-page" aria-busy={pending}>
    <div className="page scroll">
      <header className="page-head">
        <h1>{drafts.length ? t('memory.drafts', { count: drafts.length }) : t('memory.title')}</h1>
        {drafts.length > 0 && <p className="small">{t('memory.expiry')}</p>}
        <ChoiceMenu label={t('memory.project', { project })} options={projects.map(key => ({ key, name: key }))} value={project} placement="down" align="right"
          onChange={name => change({ type: 'memory', op: 'project', project: name })}/>
        {drafts.length > 0 && <Button onClick={() => confirm(!dismiss)}><Icon name="undo" size={16}/>{t('memory.discardAll')}</Button>}
      </header>
      {dismiss && drafts.length > 0 && <div className="actions">{t('memory.discardAllEffect')}
        <Button onClick={() => confirm(false)}>{t('memory.cancel')}</Button>
        <Button variant="danger" onClick={() => change({ type: 'memory', project, op: 'dismiss' }, 'memory.allDiscarded')}>{t('memory.confirmAll')}</Button>
      </div>}
      {drafts.length > 0 && <div className="memory-proposals">{drafts.map(draft =>
        <Proposal key={draft.id} draft={draft} project={project} change={change}/>)}</div>}
      {notice && <p role="status" className="small">{typeof notice === 'string' ? t(notice) : refusalText(t, notice.reason)}</p>}
      {item ? <>
        <div className="actions"><h2 className="h2">{t('memory.waterline')}</h2><span className="small mute">{t('memory.ranking')}</span></div>
        <Waterline records={records} item={item} select={select}/>
      </> : <div className="state-page"><Icon name="memory" size={30}/><h2 className="h2">{t('memory.empty')}</h2><p>{t('memory.emptyHint')}</p></div>}
    </div>
    {item && <Detail key={item.id} item={item} project={project} change={change}/>}
  </main>;
}

export function Memory({ scene }: { scene?: string }) {
  const t = useT();
  const { snapshot, error } = useView('memory', { scene });
  if (!snapshot) return <main className="state-page">{error || t('common.loading')}</main>;
  return <ProjectMemories key={snapshot.data.project} data={snapshot.data}/>;
}
