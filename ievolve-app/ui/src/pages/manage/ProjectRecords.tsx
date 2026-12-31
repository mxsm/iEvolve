import { useState } from 'react';
import { href } from '../../app/routes';
import { RecordList } from '../../components/RecordList';
import { Button, Icon, Mark } from '../../components/ui';
import type { MemoryProposal, Project, ProjectKnowledge, ProjectMemory } from '../../domain/generated';
import { useT } from '../../i18n';
import type { SubmitKnowledge } from './Knowledge';
import { Waterline } from './Waterline';

export const pendingRecord = (item: ProjectMemory) => item.status === 'candidate' || item.status === 'conflict';

function stateOf(item: ProjectMemory) {
  switch (item.status) {
    case 'active': return 'memory.current';
    case 'conflict': return 'memory.conflict';
    case 'retired': return 'memory.archive';
    default: return 'memory.confirmPending';
  }
}

function Evidence({ item, project }: { item: ProjectMemory | MemoryProposal; project: Project }) {
  const t = useT();
  const sources = project.sessions.filter(row => item.sessions?.includes(row.id));
  return <>
    <h3>{t('memory.original')}</h3>
    <div className="record-evidence">
      {item.evidence.map((line, index) => <p key={index} className="knowledge-value">{line}</p>)}
      {'source' in item && <p className="small mute">{item.source}</p>}
      {!item.evidence.length && !('source' in item && item.source) && <p className="mute">{t('memory.noEvidence')}</p>}
      {sources.map((row, i) => <a key={row.id} href={href(`/session/${row.id}`)}
        className="section-link" title={row.name}>
        {sources.length === 1 ? t('memory.originLink') : t('memory.sourceIndex', { value: i + 1 })}
        <Icon name="right" size={15}/>
      </a>)}
    </div>
  </>;
}

function Suggestion({ item, project, submit }: { item: MemoryProposal; project: Project; submit: SubmitKnowledge }) {
  const t = useT();
  const [text, change] = useState(item.text);
  const [editing, edit] = useState(false);
  const [dismissing, dismiss] = useState(false);
  return <article className="record-details">
    <div className="record-heading">
      <span className="task-pill" data-state="ask"><Mark kind="ask" size={16}/>{t('memory.confirmPending')}</span>
      {item.editable && !editing && !dismissing && <Button size="s" onClick={() => edit(true)}>
        <Icon name="edit" size={15}/>{t('memory.edit')}
      </Button>}
    </div>
    {editing ? <label className="record-editor">{t('memory.suggestion')}
      <textarea rows={4} value={text} onChange={e => change(e.target.value)} autoFocus/>
    </label> : <h2 className="record-title">{text || t('memory.proposal')}</h2>}
    <p className="record-origin">{t('memory.pendingNote')}</p>
    <Evidence item={item} project={project}/>
    <dl className="record-meta">
      <dt>{t('memory.suggestedChange')}</dt><dd>{item.summary}</dd>
      <dt>{t('memory.context')}</dt><dd>{project.name} · {t('memory.scopeProject')}</dd>
      <dt>{t('memory.state')}</dt><dd>{t(dismissing ? 'memory.discardEffect' : 'memory.pendingHint')}</dd>
    </dl>
    <div className="section-actions">
      {dismissing ? <>
        <Button onClick={() => dismiss(false)}>{t('memory.cancel')}</Button>
        <Button variant="danger" onClick={() => submit({ op: 'ignoreProposal', id: item.id })}>{t('memory.declineChange')}</Button>
      </> : <>
        {editing ? <Button onClick={() => { edit(false); change(item.text); }}>{t('memory.cancel')}</Button> :
          <Button onClick={() => dismiss(true)}>{t('memory.declineChange')}</Button>}
        <Button variant="primary" disabled={item.editable && !text.trim()} onClick={() =>
          submit({ op: 'acceptProposal', id: item.id, text: text === item.text ? null : text })}>
          {t('memory.approveChange')}
        </Button>
      </>}
    </div>
  </article>;
}

function RecordDetails({ item, project, submit }: { item: ProjectMemory; project: Project; submit: SubmitKnowledge }) {
  const t = useT();
  const [editing, setEditing] = useState(false);
  const [text, edit] = useState(item.text);
  const id = item.id;
  const active = item.status === 'active';
  const pending = pendingRecord(item);
  const status = stateOf(item);
  const state = active ? 'done' : pending ? 'ask' : 'idle';
  return <article className="record-details">
    <div className="record-heading">
      <span className="task-pill" data-state={state}>
        <Mark kind={active ? 'ok' : state === 'ask' ? 'ask' : 'idle'} size={16}/>{t(status)}
      </span>
      <span className="small mute">#{id} · {item.topic}</span>
    </div>
    {editing ? <div className="record-editor">
      <textarea rows={5} value={text} aria-label={t('memory.text')} onChange={e => edit(e.target.value)} autoFocus/>
      <p className="small mute">{t('memory.editEffect')}</p>
      <div className="actions">
        <Button onClick={() => { setEditing(false); edit(item.text); }}>{t('memory.cancel')}</Button>
        <Button variant="primary" disabled={!text.trim() || text === item.text} onClick={() => submit({ op: 'correct', id, text })}>{t('memory.save')}</Button>
      </div>
    </div> : <h2 className="record-title">{item.text}</h2>}
    <p className="record-origin">{t(active ? 'memory.activeHint' : item.status === 'conflict' ? 'memory.noticeConflict' :
      pending ? 'memory.pendingHint' : 'memory.notActive')}</p>
    <Evidence item={item} project={project}/>
    <dl className="record-meta">
      <dt>{t('memory.context')}</dt><dd>{project.name} · {item.scope}</dd>
      <dt>{t('memory.cues')}</dt><dd>{item.cues.join(' · ') || '—'}</dd>
      <dt>{t('memory.state')}</dt><dd>{item.pinned && t('memory.pinned') + ' · '}
        {item.local ? t('memory.local') : t('memory.external') + ' ' + t('memory.permission')}</dd>
    </dl>
    <details className="knowledge-more"><summary>{t('memory.details')}</summary>
      <pre tabIndex={0} role="region" aria-label={t('memory.details')}>{item.details}</pre>
    </details>
    {!editing && <div className="section-actions">
      <div className="record-options">
        {active && <Button onClick={() => submit({ op: 'pin', id, pinned: !item.pinned })}>
          <Icon name="pin" size={16}/>{t(item.pinned ? 'memory.unpin' : 'memory.pin')}</Button>}
        {!item.local && <Button onClick={() => submit({ op: 'local', id })}>{t('memory.makeLocal')}</Button>}
        <Button onClick={() => submit({ op: 'delete', id })}>{t('memory.reviewDelete')}</Button>
      </div>
      <div className="record-options">
        {item.status !== 'retired' && <Button onClick={() => setEditing(true)}>{t('memory.editMemory')}</Button>}
        {pending && <Button variant="primary" onClick={() => submit({ op: 'confirm', id })}>{t('memory.accepted')}</Button>}
      </div>
    </div>}
  </article>;
}

function Recall({ rows, current, select }: { rows: ProjectMemory[]; current: string; select: (id: string) => void }) {
  const t = useT();
  const points = rows.map(({ id, topic, text, rank, pinned }, index) => ({
    id, topic, text, pinned: pinned && rank !== null, depth: rank ? 0 : 1,
    x: 6 + (index * 37 % 88), y: rank ? Math.min(33, 6 + (rank - 1) * 1.2) : 47 + index * 19 % 46,
    ...(rows.length <= 15 ? { label: '#' + id } : {}),
  }));
  const point = points.find(p => p.id === current);
  if (!point) return null;
  return <details className="knowledge-more recall-details">
    <summary>{t('memory.showRecall')}</summary>
    <p className="small mute">{t('memory.rank')}</p>
    <Waterline records={points} item={point} select={select}/>
    <select value={current} aria-label={t('memory.select')} onChange={e => select(e.target.value)}>
      {rows.map(row => <option key={row.id} value={row.id}>#{row.id} · {row.topic} · {row.text.slice(0, 90)}</option>)}
    </select>
  </details>;
}

export function Memories({ data, project, pending, submit }: {
  data: ProjectKnowledge; project: Project; pending: boolean; submit: SubmitKnowledge;
}) {
  const t = useT();
  const [chosen, select] = useState('');
  const [archived, archive] = useState(false);
  const hasHistory = data.memories.some(row => row.status === 'retired');
  const history = !pending && archived && hasHistory;
  const records = data.memories.filter(row => pending ? pendingRecord(row) : row.status === (history ? 'retired' : 'active'));
  const entries = [
    ...(pending ? data.proposals.map(item => ({ id: 'suggest-' + item.id, item })) : []),
    ...records.map(item => ({ id: 'entry-' + item.id, item })),
  ];
  const current = entries.find(row => row.id === chosen) ?? entries[0];
  const item = current?.item;
  const title = t(pending ? 'memory.suggested' : history ? 'memory.historyScope' : 'memory.requirements');
  const panelKey = current?.id + '-' + data.revision;
  return <>
    <div className="record-layout">
      <div className="knowledge-list">
        <RecordList title={title} entries={entries} selected={current?.id ?? ''} select={select}>{({ item: row }) => {
          const suggested = 'summary' in row;
          return <>
            <Icon name={suggested ? 'memory' : row.pinned ? 'pin' : row.local ? 'lock' : 'doc'} size={19}/>
            <span><bdi className="clip" title={row.text}>{row.text || t('memory.proposal')}</bdi>
              <span className="small clip">{suggested ? t('memory.proposal') : row.topic} · {t(suggested ? 'memory.confirmPending' : stateOf(row))}</span>
            </span>
          </>;
        }}</RecordList>
        {pending && <p className="small mute">{t('memory.pendingHint')}</p>}
        {!pending && hasHistory && <button className="section-link" onClick={() => archive(!history)}>
          <Icon name="clock" size={16}/>{t(history ? 'memory.onlyActive' : 'memory.historyScope')}
        </button>}
      </div>
      {!item ? <section className="record-details record-empty" data-memory-empty>
        <Icon name="memory" size={32}/>
        <h2>{t(pending ? 'memory.noSuggestions' : 'memory.empty')}</h2>
        <p>{t(pending ? 'memory.noSuggestionsHint' : 'memory.emptyHint')}</p>
        <a className="section-link" href={href(pending ? '/manage/memory' : '/manage/suggestions', project.id ? { project: project.id } : {})}>
          {t(pending ? 'memory.viewConfirmed' : 'memory.suggested')}<Icon name="right" size={15}/>
        </a>
      </section> : 'summary' in item ? <Suggestion key={panelKey} item={item} project={project} submit={submit}/> :
        <RecordDetails key={panelKey} item={item} project={project} submit={submit}/>}
    </div>
    {item && 'status' in item && !history && !pending && <Recall rows={records} current={item.id} select={id => select('entry-' + id)}/>}
  </>;
}
