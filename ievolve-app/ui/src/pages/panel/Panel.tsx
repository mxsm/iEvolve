import { useId, useLayoutEffect, useRef, useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import type { SessionView } from '../../backend/contract';
import { href } from '../../app/routes';
import { Button, Icon, IconButton, Mark } from '../../components/ui';
import type { PanelTab } from '../../domain/types';
import { ErrorCard } from '../../components/ErrorCard';
import { refusalText, useT } from '../../i18n';
import { Changes, Review } from './Changes';
import { Source } from './Source';
import { Pager, pageSize } from './Pager';
import { LocalPreview } from './LocalPreview';
import { Publication, Verification } from '../../components/Verification';
import './panel.css';

const sampleTabs: PanelTab[] = ['diff', 'term', 'check', 'preview', 'log'];
const icons = { diff: 'branch', term: 'terminal', source: 'file', check: 'shield', plan: 'plan', preview: 'eye', log: 'clock' } as const;
type Tab = keyof typeof icons;

function reviewTabs(session: SessionView): Tab[] {
  const offered = sessionTabs(session);
  const source = offered.includes('diff') && session.files.length > 0;
  const tabs: Tab[] = [];
  for (const key of ['diff', 'term', 'source', 'check', 'plan', 'preview', 'log'] as const) {
    if (key === 'source' ? source : offered.includes(key)) tabs.push(key);
  }
  return tabs;
}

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
  onNavigate?: (target: string) => void;
  onCollapse?: () => void;
};

export function Panel({ session, compact, scene, sequence, target, onOpen, onClose, onCollapse, onNavigate }: Props) {
  const t = useT();
  const [wide, setWide] = useState(false);
  const id = useId();
  const tabs = reviewTabs(session);
  const inspect = onNavigate ?? onOpen;
  const section = target.split(':')[0];
  const single = section === 'review';
  const active = tabs.find(key => key === (single ? 'diff' : section)) ??
    (session.preview && tabs.includes('preview') ? 'preview' : tabs[0]);
  const selectedPath = useRef('');
  useLayoutEffect(() => {
    if (section === 'diff' || section === 'review' || section === 'source') {
      selectedPath.current = target.includes(':') ? target.slice(target.indexOf(':')) : '';
    }
  }, [target, section]);
  if (!active) return null;
  function changeTab(tab: Tab) {
    if (tab === active) return;
    if (tab === 'source') onOpen('source' + selectedPath.current);
    else if (tab === 'diff' && tabs.includes('source')) onOpen('review' + selectedPath.current);
    else onOpen(tab);
  }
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
        changeTab(tabs[next]);
      }}>
        {tabs.map(tab => <button key={tab} role="tab" id={id + tab} aria-controls={id}
          aria-selected={active === tab} tabIndex={active === tab ? 0 : -1}
          onClick={() => changeTab(tab)}>
          <Icon name={icons[tab]} size={16}/>
          {t(tab === 'diff' ? 'panel.reviewLabel' : tab === 'check' ? 'panel.proofLabel' : `panel.${tab}`)}
          {tab === 'diff' && session.files.length > 0 && <span aria-hidden="true">{session.files.length}</span>}
        </button>)}
      </div>
      {!compact && <IconButton icon={wide ? 'restore' : 'expand'} size={17} label={t(wide ? 'panel.restore' : 'panel.expand')} onClick={() => setWide(!wide)}/>}
      {onCollapse && <IconButton icon="shrink" size={17} label={t('panel.projectContext')} onClick={onCollapse}/>}
      <IconButton icon="close" size={17} label={t('panel.close')} onClick={onClose}/>
    </div>
    <div className="panel-body" role="tabpanel" id={id} aria-labelledby={id + active}>
      {active === 'diff' && (single
        ? <Review session={session} scene={scene} target={target} inspect={inspect} choose={onOpen}/>
        : <Changes session={session} scene={scene} target={target} inspect={inspect}/>)}
      {active === 'source' && <Source session={session} scene={scene} target={target} inspect={inspect}
        choose={onOpen} preview={tabs.includes('preview')}/>}
      {active === 'term' && <Terminal session={session} scene={scene} sequence={sequence} inspect={inspect}/>}
      {active === 'check' && <Checks session={session} inspect={inspect}/>}
      {active === 'plan' && <Plan session={session}/>}
      {active === 'preview' && (session.previewProject
        ? <LocalPreview key={session.id} session={session} project={session.previewProject}/>
        : scene === 'preview' ? <div className="panel-content scroll"><ErrorCard id="preview"/></div> : <Preview session={session}/>)}
      {active === 'log' && <Log session={session} scene={scene}/>}
    </div>
  </aside>;
}

type ContentProps = Pick<Props, 'session' | 'scene' | 'sequence'>;
type Linked = ContentProps & { inspect: Props['onOpen'] };

function Plan({ session }: ContentProps) {
  const t = useT();
  return <div className="panel-content scroll" tabIndex={0}>
    <h2 className="panel-line h2">{t('panel.plan')}</h2>
    {session.plan?.length ? <ol className="plan-steps">
      {session.plan.map((step, i) => <li key={i}>{step}</li>)}
    </ol> : <p className="mute">{t(session.planning ? 'panel.drafting' : 'panel.emptyPlan')}</p>}
  </div>;
}

function Terminal({ session, scene, sequence, inspect }: Linked) {
  const t = useT();
  const [offset, move] = useState(0);
  const revision = sequence === undefined ? undefined : [sequence, session.commands.length, session.running].join('/');
  const { snapshot, error } = useView('output', { id: session.id, offset, limit: pageSize, scene }, revision);
  const output = snapshot?.data;
  const tabs = sessionTabs(session);
  return <div className="panel-content terminal-panel scroll" tabIndex={0}>
    <div className="review-head">
      <h2>{t('panel.reviewOutput')}</h2>
      {tabs.includes('log') && <Button size="s" onClick={() => inspect('log')}>
        <Icon name="clock" size={15}/>{t('panel.log')}
      </Button>}
    </div>
    <div className="terminal-card">
      <h3 className="panel-line"><Icon name="terminal" size={17}/>{t('panel.history')}
        <span className="mute clip" title={session.project}>{session.project}</span>
      </h3>
      {!session.commands.length && <p className="mute review-note">{t('panel.emptyCommands')}</p>}
      <div className="command-list scroll" tabIndex={0} role="region" aria-label={t('panel.history')}>
        {session.commands.map(({ cmd, state, result }, i) =>
          <div key={i} className="panel-line panel-record">
            {state === 'idle' ? <span className="small mute">{t('panel.unknownResult')}</span> : <Mark kind={state} label/>}
            <code className="grow">{cmd}</code>
            <span className="small mute">{sequence !== undefined && result && /^-?\d+$/.test(result)
              ? t('panel.exit', { code: result }) : result}</span>
          </div>)}
      </div>
      <h3 className="panel-line"><Icon name="lock" size={16}/>{t('panel.output')}
        <span className="chip small mute">{t('panel.readOnly')}</span>
      </h3>
      {output?.rows.length
        ? <pre role="region" tabIndex={0} aria-label={t('panel.output')} className="terminal-output mono scroll">{output.rows.join('\n')}</pre>
        : <p className="mute review-note" role="status">{error ?? t(output ? 'panel.emptyOutput' : 'common.loading')}</p>}
      {output && <Pager offset={offset} total={output.total} move={move}/>}
    </div>
    <div className="review-end">
      {tabs.includes('diff') && <button className="review-link" onClick={() => inspect('review')}>
        {t('panel.showReview')}<Icon name="right" size={14}/>
      </button>}
      {tabs.includes('check') && <Button variant="primary" onClick={() => inspect('check')}>{t('panel.viewChecks')}</Button>}
    </div>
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

function Checks({ session, inspect }: Linked) {
  const t = useT();
  const { criteria, checks, carried, scope } = session;
  const tabs = sessionTabs(session);
  const { verdict } = session;
  const kind = verdict === 'passed' ? 'ok' : verdict === 'failed' ? 'bad' : checks.running ? 'now' : 'idle';
  return <div className="panel-content scroll proof-panel" tabIndex={0}>
    <div className="review-head">
      <h2>{t('panel.evidence')}</h2>
      {tabs.includes('term') && <Button size="s" onClick={() => inspect('term')}>
        <Icon name="terminal" size={16}/>{t('panel.viewOutput')}
      </Button>}
    </div>
    <div className="proof-count" data-state={kind}>
      <h3>
        <span>{t('panel.criteria')}</span>
        <strong>{t('panel.passed', { passed: checks.passed, total: checks.total })}</strong>
      </h3>
      <Mark kind={kind} size={38}/>
      {verdict && <p role="status">{t(`panel.task.${verdict}`)}</p>}
      {checks.total > 0 && <progress aria-label={t('panel.criteria')} value={checks.passed} max={checks.total}/>}
    </div>
    <Publication status={session.publication}/>
    {!criteria.length && <p className="mute review-note">{t('panel.emptyCriteria')}</p>}
    {criteria.map(({ state, name, from, how, verification }, i) =>
      <section key={i} className="proof-item">
        <h3><Mark kind={state} size={18} label/>{name}</h3>
        {session.canControl !== undefined && state === 'idle' && <p className="small mute">{t('panel.noEvidence')}</p>}
        <p className="mute">{from === 'session' ? t('panel.savedCheck') : from}{how && ' · ' + how}</p>
        <Verification proof={verification}/>
        {tabs.includes('diff') && session.files.filter(file => file.criterion === i).map(file =>
          <button key={file.token ?? file.dir + file.name} className="review-link small"
            title={t('panel.relatedFile')} onClick={() => inspect('source:' + file.dir + file.name)}>
            <Icon name="file" size={15}/>{file.dir + file.name}<Icon name="right" size={14}/>
          </button>)}
      </section>)}
    {carried.length > 0 && <h3 className="panel-line">{t('panel.carried')}</h3>}
    {carried.map(({ kind, text, note }) =>
      <div key={text} className="panel-line panel-record">
        {kind === 'mem' ? <Mark kind="mem" label/> : <Icon name="pack"/>}
        <div><p>{text}</p><p className="small mute">{note}</p></div>
      </div>)}
    {scope.length > 0 && <h3 className="panel-line">{t('panel.scope')}</h3>}
    {scope.map(({ icon, text }) => <p className="panel-line small mute" key={text}><Icon name={icon} size={16}/>{text}</p>)}
    <div className="review-end">
      {tabs.includes('diff') && <button className="review-link" onClick={() => inspect('review')}>
        {t('panel.showReview')}<Icon name="right" size={14}/>
      </button>}
      <a className="btn primary" href={href('/monitor/delivery', { project: session.id })}>
        {t('nav.delivery')}<Icon name="right" size={15}/>
      </a>
    </div>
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
