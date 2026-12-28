import { useEffect, useReducer, useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import { ApprovalCard } from '../../components/ApprovalCard';
import { Button } from '../../components/ui';
import type { KnowledgeChange, MemoryProposal, Project, ProjectKnowledge, ProjectMemory, ProjectPack } from '../../domain/generated';
import { refusalText, useT } from '../../i18n';
import { Waterline } from './Waterline';
import './packs.css';
import './knowledge.css';

type Submit = (change: KnowledgeChange) => void;

function Suggestion({ item, submit }: { item: MemoryProposal; submit: Submit }) {
  const t = useT();
  const [text, edit] = useState(item.text);
  return <article className="memory-proposal card gold">
    <h3>{item.summary}</h3>
    {item.editable ? <textarea aria-label={t('memory.suggestion')} rows={3} value={text}
      onChange={e => edit(e.target.value)}/> : <p>{text}</p>}
    {item.evidence.map((line, i) => <p className="small" key={i}>{line}</p>)}
    <div className="actions">
      <Button disabled={!text.trim()} onClick={() => submit({ op: 'acceptProposal', id: item.id, text: text === item.text ? null : text })}>
        {t('memory.confirmRemember')}
      </Button>
      <Button onClick={() => submit({ op: 'ignoreProposal', id: item.id })}>{t('memory.discard')}</Button>
    </div>
  </article>;
}

function RecordDetails({ item, submit }: { item: ProjectMemory; submit: Submit }) {
  const t = useT();
  const [editing, setEditing] = useState(false);
  const [text, edit] = useState(item.text);
  const id = item.id;
  return <article className="card knowledge-record">
    <h2 className="h2">#{id} · {item.topic}</h2>
    {editing ? <>
      <textarea rows={5} value={text} aria-label={t('memory.text')} onChange={e => edit(e.target.value)}/>
      <p className="small mute">{t('memory.editEffect')}</p>
      <div className="actions">
        <Button variant="primary" disabled={!text.trim() || text === item.text} onClick={() => submit({ op: 'correct', id, text })}>{t('memory.save')}</Button>
        <Button onClick={() => setEditing(false)}>{t('memory.cancel')}</Button>
      </div>
    </> : <>
      <p className="knowledge-value">{item.text}</p>
      <div className="actions">
        {item.status !== 'retired' && <Button onClick={() => setEditing(true)}>{t('memory.editMemory')}</Button>}
        {item.status === 'active' && <Button onClick={() => submit({ op: 'pin', id, pinned: !item.pinned })}>
          {t(item.pinned ? 'memory.unpin' : 'memory.pin')}</Button>}
        {['candidate', 'conflict'].includes(item.status) &&
          <Button onClick={() => submit({ op: 'confirm', id })}>{t('memory.accepted')}</Button>}
        {!item.local && <Button onClick={() => submit({ op: 'local', id })}>{t('memory.makeLocal')}</Button>}
        <Button onClick={() => submit({ op: 'delete', id })}>{t('memory.reviewDelete')}</Button>
      </div>
    </>}
    <p className="small mute">{item.local ? t('memory.local') : t('memory.external') + ' ' + t('memory.permission')}</p>
    <dl className="kv">
      <dt>{t('memory.state')}</dt><dd>{item.status} {item.pinned && t('memory.pinned')}</dd>
      <dt>{t('memory.context')}</dt><dd>{item.scope}</dd>
      <dt>{t('memory.cues')}</dt><dd>{item.cues.join(' · ') || '—'}</dd>
      <dt>{t('memory.source')}</dt><dd>{item.source}</dd>
    </dl>
    {item.evidence.map((line, i) => <p className="knowledge-value" key={i}>{line}</p>)}
    <details><summary>{t('memory.details')}</summary><pre>{item.details}</pre></details>
  </article>;
}

function Memories({ data, submit }: { data: ProjectKnowledge; submit: Submit }) {
  const t = useT();
  const [id, select] = useState('');
  const rows = data.memories;
  const entry = rows.find(row => row.id === id) ?? rows[0];
  const points = rows.map(({ id, topic, text, rank, pinned }, i) => ({
    id, topic, text, pinned: pinned && rank !== null, depth: rank ? 0 : 1,
    x: 6 + (i * 37 % 88), y: rank ? 6 + (rank - 1) * 1.2 : 47 + i * 19 % 46,
    ...(rows.length <= 15 ? { label: '#' + id } : {}),
  }));
  const point = points.find(p => p.id === entry?.id);
  return <>
    {data.proposals.length > 0 && <>
      <h2 className="h2">{t('memory.suggested')}</h2>
      <div className="memory-proposals">{data.proposals.map(item =>
        <Suggestion key={item.id + data.revision} item={item} submit={submit}/>)}</div>
    </>}
    {entry && point ? <div className="memory-columns">
      <section>
        <h2 className="h2">{t('memory.rank')}</h2>
        <Waterline records={points} item={point} select={select}/>
        <select value={entry.id} aria-label={t('memory.select')} onChange={e => select(e.target.value)}>
          {rows.map(r => <option key={r.id} value={r.id}>#{r.id} · {r.topic} · {r.text.slice(0, 90)}</option>)}
        </select>
      </section>
      <RecordDetails key={entry.id + data.revision} item={entry} submit={submit}/>
    </div> : <p role="status" data-memory-empty>{t('memory.empty')}</p>}
  </>;
}

function Benefit({ item }: { item: ProjectPack }) {
  const t = useT();
  return <span className={item.proven ? 'small c-ok' : 'small c-sun'}>{t(item.proven ? 'packs.proven' : 'packs.claim')}</span>;
}

function PackDetails({ item, submit }: { item: ProjectPack; submit: Submit }) {
  const [reason, explain] = useState('');
  const t = useT();
  const { id, version, review } = item;
  return <section className="knowledge-record card">
    <h2 className="h2">{item.title} · v{version}</h2>
    <Benefit item={item}/>
    <p><code>{id}</code> · {item.stage} {item.selected && t('packs.selected')}</p>
    <p className="small mute">{item.origin}</p>
    <h3>{t('packs.instructions')}</h3><pre>{item.skill}</pre>
    <h3>{t('packs.policy')}</h3><pre>{item.policy}</pre>
    <h3>{t('packs.commands')}</h3><pre>{item.checks}</pre>
    <h3>{t('packs.evaluation')}</h3><pre>{item.evaluation || t('memory.noEvidence')}</pre>
    {review && <p className="small mute">{t('packs.help')}</p>}
    <div className="actions">
      {review && <Button variant="primary" onClick={() => submit({ op: 'reviewPack', id, version, step: review })}>
        {t(review === 'trial' ? 'packs.reviewTrial' : 'packs.reviewActive')}</Button>}
      {item.selected && <Button onClick={() => submit({ op: 'disablePack', id, version })}>{t('packs.disable')}</Button>}
    </div>
    {item.rejectable && <div className="actions">
      <input className="grow" value={reason} onChange={e => explain(e.target.value)}
        placeholder={t('packs.reason')} aria-label={t('packs.reason')}/>
      <Button disabled={!reason.trim()} onClick={() => submit({ op: 'rejectPack', id, version, reason })}>{t('packs.reject')}</Button>
    </div>}
  </section>;
}

function Versions({ data, submit }: { data: ProjectKnowledge; submit: Submit }) {
  const t = useT();
  const [selected, select] = useState('');
  const key = (p: ProjectPack) => p.id + ':' + p.version;
  const item = data.packs.find(row => key(row) === selected) ?? data.packs[0];
  if (!data.learning || !item) return <p role="status" data-packs-empty>{t(data.learning ? 'packs.empty' : 'packs.unavailable')}</p>;
  return <div className="pack-grid">
    <section aria-label={t('packs.list')}>
      {data.packs.map(row => <button key={key(row)} className="pack-entry" aria-pressed={key(row) === key(item)}
        onClick={() => select(key(row))}>
        <span className="grow">{row.title}<span className="small mute">{t('packs.version', { version: row.version })} · {row.stage}</span></span>
        <Benefit item={row}/>
      </button>)}
    </section>
    <PackDetails key={key(item) + data.revision} item={item} submit={submit}/>
  </div>;
}

function Board({ project, packs }: { project: string; packs: boolean }) {
  const t = useT();
  const backend = useBackend();
  const [tick, refresh] = useReducer(n => n + 1, 0);
  const [busy, setBusy] = useState(false);
  const [status, report] = useState('');
  const { snapshot, error } = useView('knowledge', { project }, String(tick));
  const [poll, next] = useReducer(n => n + 1, 0);
  const approval = useView('knowledgeReview', { project }, String(poll));
  const request = approval.snapshot?.data;
  useEffect(() => {
    if (!busy && !request) return;
    const timer = setTimeout(next, 300);
    return () => clearTimeout(timer);
  }, [busy, approval]);
  useEffect(() => {
    if (request) document.querySelector('.knowledge .approval-card')?.scrollIntoView?.({ block: 'start' });
  }, [request?.id]);
  if (!snapshot) return <p role="status">{error ?? t('common.loading')}</p>;
  const data = snapshot.data;
  const submit = async (change: KnowledgeChange) => {
    if (busy || request) return;
    setBusy(true);
    report('');
    try {
      const result = await backend.act({ type: 'manageKnowledge', project, revision: data.revision, change });
      if (result.kind === 'done') report(t('memory.updated'));
      else if (result.kind === 'stale') report(t('memory.staleReview'));
      else if (result.reason.code === 'approval_declined') report(t('memory.deny'));
      else if (result.reason.code === 'pack_review_changed') report(t('memory.staleReview'));
      else report(refusalText(t, result.reason));
    } catch { report(t('common.failed')); }
    finally { setBusy(false); refresh(); next(); }
  };
  return <>
    <div className="actions">
      <Button size="s" disabled={busy} onClick={refresh}>{t('memory.reload')}</Button>
      <p role="status">{status || (busy && t('memory.waiting'))}</p>
    </div>
    {request && <ApprovalCard key={request.id} request={request} onAnswered={next}/>}
    <fieldset className="knowledge-controls" disabled={busy || !!request}>
      {packs ? <Versions data={data} submit={submit}/> : <Memories data={data} submit={submit}/>}
    </fieldset>
  </>;
}

export function Knowledge({ projects, packs }: { projects: Project[]; packs: boolean }) {
  const t = useT();
  const [selected, choose] = useState('');
  const project = projects.find(p => p.id === selected)?.id ?? projects[0]?.id;
  return <main className="knowledge page scroll packs">
    <header className="page-head">
      <h1>{t(packs ? 'nav.packs' : 'memory.title')}</h1>
      {project && <select aria-label={t('nav.project')} value={project} onChange={e => choose(e.target.value)}>
        {projects.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
      </select>}
    </header>
    {project ? <Board key={project} project={project} packs={packs}/> : <p>{t('nav.noProjects')}</p>}
  </main>;
}
