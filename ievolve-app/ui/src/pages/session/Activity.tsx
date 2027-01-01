import { useId, useState, type ReactNode } from 'react';
import type { SessionView } from '../../backend/contract';
import { Icon, Mark } from '../../components/ui';
import type { SessionItem } from '../../domain/types';
import { formatNumber, useT } from '../../i18n';
import type { Activity } from './history';

type Event = Extract<SessionItem, { kind: 'step' }>;
type Open = { onOpen?: (target: string) => void };

function LineCounts({ add, del }: { add: number; del: number }) {
  return <span className="stat">
    {add > 0 && <span className="c-ok">+{formatNumber(add)}</span>}
    {del > 0 && <span className="c-bad">−{formatNumber(del)}</span>}
  </span>;
}

export function WorkerStep({ item }: { item: Extract<SessionItem, { kind: 'progress' }> }) {
  const t = useT();
  const { step } = item;
  const text = t(`session.worker.${step.action}`, { value: 'value' in step ? step.value : '' });
  const icon = step.action === 'checkPassed' ? 'ok'
    : ['checkFailed', 'failed', 'hookBlocked'].includes(step.action) ? 'bad'
      : step.action === 'edit' ? 'edit' : 'eye';
  return <Step item={{ kind: 'step', icon, text }}/>;
}

export function Step({ item, onOpen, command }: { item: Event; command?: string } & Open) {
  const t = useT();
  const [expanded, setExpanded] = useState(false);
  const { icon, detail, open } = item;
  const clickable = detail || (open && onOpen);
  const content = <>
    {icon === 'now' ? <span className="chat-running" role="img" aria-label={t('common.statusNow')}/>
      : icon === 'ok' ? <Mark kind="ok" label/>
      : <Icon name={icon === 'edit' || open === 'diff' ? 'edit'
        : icon === 'bad' || open === 'term' ? 'terminal' : 'eye'} size={17}/>}
    {command ? <code>{command}</code> : <span>{item.text.split(/(`[^`]+`)/).map((part, i) =>
      i % 2 ? <code key={i}>{part.slice(1, -1)}</code> : part)}</span>}
    {icon === 'bad' && <Mark kind="bad" label/>}
    {(item.add || item.del) ? <LineCounts add={item.add ?? 0} del={item.del ?? 0}/> : null}
    {item.tail && <span className="step-time">{item.tail}</span>}
    {clickable && <Icon name={expanded ? 'down' : 'right'} size={14}/>}
  </>;
  return <div className="chat-step" data-step={icon}>
    {clickable
      ? <button className="step-line" aria-expanded={detail ? expanded : undefined}
          onClick={() => detail ? setExpanded(!expanded) : open && onOpen?.(open)}>{content}</button>
      : <div className="step-line">{content}</div>}
    {expanded && <pre className="mono">{detail?.join('\n')}</pre>}
  </div>;
}

export function ActivitySummary({ activity, expanded, toggle, onOpen }: Open & {
  activity: Activity; expanded: boolean; toggle: (button: HTMLButtonElement) => void;
}) {
  const t = useT();
  const id = useId();
  const { counts, items } = activity;
  const label = Array.from(counts, ([kind, count]) => t(`session.activity.${kind}`, { count })).join(' · ');
  const total = Array.from(counts.values()).reduce((sum, count) => sum + count, 0);
  const icon = counts.has('command') ? 'terminal' : counts.has('search') ? 'search'
    : counts.has('edit') ? 'edit' : 'eye';
  return <div className="chat-activity">
    <button type="button" className="step-line" aria-expanded={expanded} onClick={event => toggle(event.currentTarget)}
      aria-controls={expanded ? id : undefined} aria-label={label} title={label}>
      <Icon name={icon} size={17}/>
      <span className="clip">{label}</span>
      {counts.size > 1 && <span className="activity-total clip">{t('session.activity.total', { count: total })}</span>}
      <Icon name={expanded ? 'down' : 'right'} size={14}/>
    </button>
    {expanded && <ol id={id} className="activity-details scroll" aria-label={label} tabIndex={0}>
      {items.map((item, i) => <li key={item.kind === 'progress' ? item.seq : i}>
        {item.kind === 'progress' ? <WorkerStep item={item}/> : <Step item={item} onOpen={onOpen}/>}
      </li>)}
    </ol>}
  </div>;
}

export function EditSummary({ edits, onOpen }: { edits: Event[] } & Open) {
  const t = useT();
  const [expanded, setExpanded] = useState(false);
  return <div className="chat-edits">
    <button className="step-line" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
      <Icon name="edit" size={17}/>
      {t('session.edited', { count: edits.length })}
      <LineCounts add={edits.reduce((sum, item) => sum + (item.add ?? 0), 0)}
        del={edits.reduce((sum, item) => sum + (item.del ?? 0), 0)}/>
      <Icon name={expanded ? 'down' : 'right'} size={14}/>
    </button>
    {expanded && edits.map(item => <Step key={item.open} item={item} onOpen={onOpen}/>)}
  </div>;
}

export function TaskPlan({ session, children }: { session: SessionView; children?: ReactNode }) {
  const t = useT();
  const [expanded, setExpanded] = useState(true);
  const { plan, criteria } = session;
  // Saved plan steps are text only. Only criteria have independently verified states.
  const hasPlan = !!plan?.length;
  return <section className="chat-plan">
    <button aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
      {t(hasPlan || session.canControl === undefined ? 'session.taskPlan' : 'panel.criteria')}{' '}
      {!hasPlan && <span className="plan-count">{formatNumber(criteria.filter(row => row.state === 'ok').length)}
        {' / '}{formatNumber(criteria.length)}</span>}
      <Icon name="down" size={16} width={2}/>
    </button>
    {expanded && (hasPlan
      ? <ol>{plan.map((line, i) => <li key={i}>{line}</li>)}</ol>
      : <ul>{criteria.map(({ name, state }, i) => <li key={i} data-state={state}>
          <Mark kind={state} label size={18}/><span>{name}</span>
        </li>)}</ul>)}
    {expanded && children}
  </section>;
}
