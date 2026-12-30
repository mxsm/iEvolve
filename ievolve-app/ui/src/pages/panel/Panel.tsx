import { useId, useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import type { SessionView } from '../../backend/contract';
import { Button, CheckBars, Icon, IconButton, Mark } from '../../components/ui';
import type { PanelTab } from '../../domain/types';
import { ErrorCard } from '../../components/ErrorCard';
import { refusalText, useT } from '../../i18n';
import { Changes } from './Changes';
import { LocalPreview } from './LocalPreview';
import { Publication, Verification } from '../../components/Verification';
import './panel.css';

const sampleTabs: PanelTab[] = ['diff', 'term', 'check', 'preview', 'log'];
const pageSize = 100;

export function sessionTabs(session: SessionView) {
  return session.canControl === undefined ? sampleTabs : session.tabs;
}

type Props = {
  session: SessionView;
  compact?: boolean;
  scene?: string;
  sequence?: number;
  target: string;
  onOpen: (target: string) => void;
  onClose: () => void;
  onCollapse?: () => void;
};

export function Panel({ session, compact, scene, sequence, target, onOpen, onClose, onCollapse }: Props) {
  const t = useT();
  const [wide, setWide] = useState(false);
  const id = useId();
  const tabs = sessionTabs(session);
  const active = tabs.find(key => key === target.split(':')[0]) ??
    (session.preview && tabs.includes('preview') ? 'preview' : tabs[0]);
  if (!active) return null;
  return <aside className="session-panel" data-wide={wide} aria-label={t('panel.details')}>
    <div className="panel-head">
      <div role="tablist" aria-label={t('panel.tabs')} onKeyDown={event => {
        const at = tabs.indexOf(active);
        const next = {
          ArrowRight: (at + 1) % tabs.length, ArrowLeft: (at + tabs.length - 1) % tabs.length,
          Home: 0, End: tabs.length - 1,
        }[event.key];
        if (next === undefined || !tabs[next]) return;
        event.preventDefault();
        event.currentTarget.querySelectorAll<HTMLButtonElement>('[role=tab]')[next]?.focus();
        onOpen(tabs[next]);
      }}>
        {tabs.map(tab => <button key={tab} role="tab" id={id + tab} aria-controls={id}
          aria-selected={active === tab} tabIndex={active === tab ? 0 : -1}
          onClick={() => onOpen(tab)}>{t(`panel.${tab}`)}</button>)}
      </div>
      {!compact && <IconButton icon={wide ? 'restore' : 'expand'} size={17} label={t(wide ? 'panel.restore' : 'panel.expand')} onClick={() => setWide(!wide)}/>}
      {onCollapse && <IconButton icon="shrink" size={17} label={t('panel.collapse')} onClick={onCollapse}/>}
      <IconButton icon="close" size={17} label={t('panel.close')} onClick={onClose}/>
    </div>
    <div className="panel-body" role="tabpanel" id={id} aria-labelledby={id + active}>
      {active === 'diff' && <Changes session={session} scene={scene} target={target}/>}
      {active === 'term' && <Terminal session={session} scene={scene} sequence={sequence}/>}
      {active === 'check' && <Checks session={session}/>}
      {active === 'plan' && <Plan session={session}/>}
      {active === 'preview' && (session.previewProject
        ? <LocalPreview key={session.id} session={session} project={session.previewProject}/>
        : scene === 'preview' ? <div className="panel-content scroll"><ErrorCard id="preview"/></div> : <Preview session={session}/>)}
      {active === 'log' && <Log session={session} scene={scene}/>}
    </div>
  </aside>;
}

function Pager({ offset, total, move }: { offset: number; total: number; move: (offset: number) => void }) {
  const t = useT();
  if (total <= pageSize) return null;
  return <div className="panel-line small">
    <Button size="s" disabled={!offset} onClick={() => move(offset - pageSize)}>{t('panel.previous')}</Button>
    <span className="grow mute" role="status">{t('panel.range', { start: offset + 1, end: Math.min(offset + pageSize, total), total })}</span>
    <Button size="s" disabled={offset + pageSize >= total} onClick={() => move(offset + pageSize)}>{t('panel.next')}</Button>
  </div>;
}

type ContentProps = Pick<Props, 'session' | 'scene' | 'sequence'>;

function Plan({ session }: ContentProps) {
  const t = useT();
  return <div className="panel-content scroll" tabIndex={0}>
    <h2 className="panel-line h2">{t('panel.plan')}</h2>
    {session.plan?.length ? <ol className="plan-steps">
      {session.plan.map((step, i) => <li key={i}>{step}</li>)}
    </ol> : <p className="mute">{t(session.planning ? 'panel.drafting' : 'panel.emptyPlan')}</p>}
  </div>;
}

function Terminal({ session, scene, sequence }: ContentProps) {
  const t = useT();
  const [offset, move] = useState(0);
  const revision = sequence === undefined ? undefined : [sequence, session.commands.length, session.running].join('/');
  const { snapshot, error } = useView('output', { id: session.id, offset, limit: pageSize, scene }, revision);
  const output = snapshot?.data;
  return <div className="panel-content scroll" tabIndex={0}>
    <h2 className="panel-line h2"><Icon name="term"/>{t('panel.history')}</h2>
    {!session.commands.length && <p className="mute">{t('panel.emptyCommands')}</p>}
    {session.commands.map(({ cmd, state, result }, i) =>
      <div key={i} className="panel-line panel-record">
        {state === 'idle' ? <span className="small mute">{t('panel.unknownResult')}</span> : <Mark kind={state} label/>}
        <code className="grow">{cmd}</code>
        <span className="small mute">{sequence !== undefined && result ? t('panel.exit', { code: result }) : result}</span>
      </div>)}
    <h3 className="panel-line"><Icon name="lock" size={16}/>{t('panel.output')}<span className="chip small mute">{t('panel.readOnly')}</span></h3>
    {output?.rows.length
      ? <pre role="region" aria-label={t('panel.output')} className="terminal-output mono">{output.rows.join('\n')}</pre>
      : <p className="mute" role="status">{error ?? t(output ? 'panel.emptyOutput' : 'common.loading')}</p>}
    {output && <Pager offset={offset} total={output.total} move={move}/>}
  </div>;
}

function Log({ session, scene }: ContentProps) {
  const t = useT();
  const [offset, move] = useState(0);
  const { snapshot, error } = useView('log', { id: session.id, offset, limit: pageSize, scene });
  const log = snapshot?.data;
  return <div className="panel-content scroll" tabIndex={0}>
    <h2 className="panel-line h2"><Icon name="clock"/>{t('panel.log')}</h2>
    {log?.rows.length
      ? <ol aria-label={t('panel.log')}>{log.rows.map(({ at, text, bad }, index) =>
          <li className="panel-line panel-record" key={index}>
            <time className="mono mute">{at}</time>
            {bad && <Mark kind="bad" label/>}
            <span className={bad ? 'mono c-bad' : 'mono'}>{text}</span>
          </li>)}</ol>
      : <p className="mute" role="status">{error ?? t(log ? 'panel.emptyLog' : 'common.loading')}</p>}
    {log && <Pager offset={offset} total={log.total} move={move}/>}
  </div>;
}

function Checks({ session }: ContentProps) {
  const t = useT();
  const { criteria, checks, carried, scope } = session;
  return <div className="panel-content scroll" tabIndex={0}>
    <h2 className="panel-line h2">
      <span className="grow">{t('panel.criteria')}</span><CheckBars {...checks}/>{t('panel.passed', { passed: checks.passed, total: checks.total })}
    </h2>
    {session.verdict && <p role="status" className="panel-line">
      <Mark kind={session.verdict === 'passed' ? 'ok' : session.verdict === 'failed' ? 'bad' : 'idle'}/>
      {t(`panel.task.${session.verdict}`)}
    </p>}
    <Publication status={session.publication}/>
    {!criteria.length && <p className="mute">{t('panel.emptyCriteria')}</p>}
    {criteria.map(({ state, name, from, how, verification }, i) =>
      <div key={i} className="panel-line panel-record">
        {session.canControl !== undefined && state === 'idle'
          ? <span className="small mute">{t('panel.noEvidence')}</span> : <Mark kind={state} label/>}
        <div><p>{name}</p><p className="small mute">{from === 'session' ? t('panel.savedCheck') : from}{how && ' · ' + how}</p>
          <Verification proof={verification}/></div>
      </div>)}
    {carried.length > 0 && <h3 className="panel-line">{t('panel.carried')}</h3>}
    {carried.map(({ kind, text, note }) =>
      <div key={text} className="panel-line panel-record">
        {kind === 'mem' ? <Mark kind="mem" label/> : <Icon name="pack"/>}
        <div><p>{text}</p><p className="small mute">{note}</p></div>
      </div>)}
    {scope.length > 0 && <h3 className="panel-line">{t('panel.scope')}</h3>}
    {scope.map(({ icon, text }) => <p className="panel-line small mute" key={text}><Icon name={icon} size={16}/>{text}</p>)}
  </div>;
}

/** A local table with selectable elements. No URL, frame, HTML string or download. */
function Preview({ session }: ContentProps) {
  const t = useT();
  const backend = useBackend();
  const [selected, select] = useState<number | 'action'>();
  const [notice, report] = useState<'panel.quoted' | 'panel.previewChanged' | 'panel.quoteFailed' | Refused>();
  const [busy, setBusy] = useState(false);
  const preview = session.preview;
  if (!preview) return <div className="state-page"><Icon name="eye" size={26}/>{t('panel.emptyPreview')}</div>;
  const { title, columns, rows, action } = preview;
  const selection = selected === 'action' ? action : selected === undefined ? undefined : columns[selected];
  async function quote() {
    if (!selection) return;
    setBusy(true);
    try {
      const result = await backend.act({
        type: 'message', id: session.id, text: t('panel.quoteMessage', { title, selection }), queue: false,
      });
      report(result.kind === 'done' ? 'panel.quoted' : result.kind === 'refused' ? result : 'panel.previewChanged');
    } catch {
      report('panel.quoteFailed');
    } finally {
      setBusy(false);
    }
  }
  function pick(value: number | 'action') {
    select(value === selected ? undefined : value);
    report(undefined);
  }
  return <div className="panel-content scroll" tabIndex={0}>
    <div className="panel-line small mute"><Icon name="eye" size={16}/>{t('panel.staticPreview')}</div>
    <section className="preview-sheet" aria-label={t('panel.samplePage')}>
      <div className="panel-line">
        <h2 className="h2 grow">{title}</h2>
        <Button size="s" variant="primary" aria-pressed={selected === 'action'} onClick={() => pick('action')}>{action}</Button>
      </div>
      <div className="scroll" tabIndex={0} role="region" aria-label={t('panel.reconciliation')}>
        <table className="table num" aria-label={title}>
          <thead><tr>{columns.map((column, index) =>
            <th key={index} scope="col"><button aria-pressed={selected === index} onClick={() => pick(index)}>{column}</button></th>)}</tr></thead>
          <tbody>{rows.map((row, index) => <tr key={index}>{row.map((value, i) =>
            <td key={i} data-selected={i === selected}>{value}</td>)}</tr>)}</tbody>
        </table>
      </div>
    </section>
    <div className="panel-line">
      <Icon name="pick" size={17}/>
      <span className="grow small">{selection ? t('panel.selected', { selection }) : t('panel.selectHint')}</span>
      <Button size="s" disabled={!selection || busy} onClick={quote}>{t('panel.quote')}</Button>
    </div>
    <p role="status" className="small mute">{typeof notice === 'string' ? t(notice) : notice && refusalText(t, notice.reason)}</p>
  </div>;
}
