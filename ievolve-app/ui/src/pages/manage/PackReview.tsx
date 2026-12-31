import { useState } from 'react';
import { href } from '../../app/routes';
import { RecordList } from '../../components/RecordList';
import { Button, Icon, Mark } from '../../components/ui';
import type { PackComparison, ProjectKnowledge, ProjectPack } from '../../domain/generated';
import { useT } from '../../i18n';
import type { SubmitKnowledge } from './Knowledge';

const stages = [
  ['draft', 'packs.draft'], ['practiced', 'packs.practiced'], ['behavior_verified', 'packs.verified'],
  ['canary', 'packs.trialState'], ['active', 'packs.active'], ['suspended', 'packs.suspended'], ['retired', 'packs.retired'],
] as const;

function Stage({ item }: { item: ProjectPack }) {
  const t = useT();
  if (!item.selected && (item.stage === 'active' || item.stage === 'canary')) return t('packs.inactive');
  for (const [stage, key] of stages) if (item.stage === stage) return t(key);
  return item.stage;
}

function Benefit({ item }: { item: ProjectPack }) {
  const t = useT();
  return <span className={item.proven ? 'c-ok' : 'benefit-unproven'}>{t(item.proven ? 'packs.proven' : 'packs.claim')}</span>;
}

function Score({ label, value, total }: { label: string; value: number; total: number }) {
  return <div className="pack-progress">
    <span>{label}</span>
    <progress aria-label={label} max={total || 1} value={value}/>
    <b>{value} / {total}</b>
  </div>;
}

function Assessment({ comparison }: { comparison: PackComparison }) {
  const t = useT();
  const { candidate, baseline, observed, planned, behavior } = comparison;
  return <>
    <div className="record-heading">
      <h3>{t('packs.independent')}</h3>
      <span className="assessment-result">
        <Mark kind={behavior === 'verified' ? 'ok' : behavior === 'failed' ? 'bad' : 'idle'} size={17}/>
        {t(behavior === 'verified' ? 'packs.verified' : behavior === 'failed' ? 'packs.failed' : 'packs.incomplete')}
      </span>
    </div>
    {observed > 0 && <div className="pack-pairs">
      <Score label={t('packs.baseline')} value={baseline} total={observed}/>
      <Score label={t('packs.candidate')} value={candidate} total={observed}/>
    </div>}
    <p className="small mute">{t('packs.matched', { observed, planned })}</p>
  </>;
}

function PackDetails({ item, submit }: { item: ProjectPack; submit: SubmitKnowledge }) {
  const [reason, explain] = useState('');
  const [mode, set] = useState<'read' | 'disable' | 'reject'>('read');
  const t = useT();
  const { id, version, review, trial, selected } = item;
  const state = selected && item.stage === 'canary' ? 'now' : item.stage === 'suspended' ? 'bad' : selected ? 'done' : 'idle';
  return <article className="record-details pack-review">
    <div className="record-heading">
      <span className="task-pill" data-state={state}>
        <Mark kind={state === 'done' ? 'ok' : state} size={16}/><Stage item={item}/>{selected && ' · ' + t('packs.selected')}
      </span>
      <Benefit item={item}/>
    </div>
    <h2 className="record-title">{item.title}</h2>
    <p className="record-origin"><code>{item.id}</code> · {t('packs.version', { version })}</p>
    {trial && <div className="pack-trial">
      <h3>{t('packs.progress')}</h3>
      <Score label={t('packs.trialState')} value={trial.triggered} total={trial.required}/>
      <p>{t('packs.triggers', { value: trial.triggered })}</p>
      <p className="small mute">{t('packs.triggerNote')}</p>
    </div>}
    {item.comparison && <Assessment comparison={item.comparison}/>}
    {item.checks && <div className="pack-checks">
      <Icon name="terminal" size={18}/><code>{item.checks}</code>
    </div>}
    <details className="knowledge-more">
      <summary>{t('packs.rawReport')}</summary>
      <pre tabIndex={0} role="region" aria-label={t('packs.evaluation')}>{item.evaluation || t('memory.noEvidence')}</pre>
    </details>
    <details className="knowledge-more">
      <summary>{t('packs.instructions')}</summary>
      <pre tabIndex={0} role="region" aria-label={t('packs.instructions')}>{item.skill}</pre>
      <h4>{t('packs.policy')}</h4><pre tabIndex={0} role="region" aria-label={t('packs.policy')}>{item.policy}</pre>
      <h4>{t('packs.packOrigin')}</h4><p className="small mute">{item.origin}</p>
    </details>
    {review && <p className="pack-guidance mute small">{t('packs.help')}</p>}
    {mode === 'read' ? <div className="section-actions">
      <div className="record-options">
        {selected && <Button onClick={() => set('disable')}>{t('packs.disable')}</Button>}
        {item.rejectable && <Button onClick={() => set('reject')}>{t('packs.reject')}</Button>}
      </div>
      {review && <Button variant="primary" onClick={() => submit({ op: 'reviewPack', id, version, step: review })}>
        {t(review === 'trial' ? 'packs.reviewTrial' : 'packs.reviewActive')}</Button>}
    </div> : <div className="record-editor">
      {mode === 'disable' ? <p>{t('packs.disableEffect')}</p> : <label>
        {t('packs.rejectPrompt')}
        <input autoFocus value={reason} onChange={e => explain(e.target.value)} placeholder={t('packs.reason')} aria-label={t('packs.reason')}/>
      </label>}
      <div className="record-options">
        <Button onClick={() => { set('read'); explain(''); }}>{t('memory.cancel')}</Button>
        {mode === 'disable' ? <Button variant="danger" onClick={() => submit({ op: 'disablePack', id, version })}>
          {t('packs.reviewDisable')}
        </Button> : <Button variant="danger" disabled={!reason.trim()} onClick={() => submit({ op: 'rejectPack', id, version, reason })}>
          {t('packs.reviewReject')}
        </Button>}
      </div>
    </div>}
  </article>;
}

export function Versions({ data, project, submit }: { data: ProjectKnowledge; project: string; submit: SubmitKnowledge }) {
  const t = useT();
  const [selected, select] = useState('');
  const entries = data.packs.map(item => ({ id: item.id + ':' + item.version, item }));
  const current = entries.find(row => row.id === selected) ?? entries[0];
  if (!data.learning || !current) return <section className="record-details record-empty" data-packs-empty>
    <Icon name="pack" size={32}/><h2>{t(data.learning ? 'packs.empty' : 'packs.unavailable')}</h2>
    {data.learning && <>
      <p>{t('packs.emptyHint')}</p>
      <a className="section-link" href={href('/settings/learning', { project })}>{t('packs.openSettings')}<Icon name="right" size={15}/></a>
    </>}
  </section>;
  return <div className="record-layout">
    <div className="knowledge-list">
      <RecordList title={t('packs.projectPacks')} entries={entries} selected={current.id} select={select}
        className="pack-entry">{({ item }) => <>
        <Icon name={item.selected ? 'pulse' : 'pack'} size={19}/>
        <span>
          <bdi className="clip" title={item.title}>{item.title}</bdi>{' '}
          <span className="small clip">{t('packs.version', { version: item.version })} · <Stage item={item}/></span>
          <span className="small clip"><Benefit item={item}/></span>
        </span>
      </>}</RecordList>
    </div>
    <PackDetails key={current.id + data.revision} item={current.item} submit={submit}/>
  </div>;
}
