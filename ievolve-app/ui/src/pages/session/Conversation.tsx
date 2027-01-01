import { createContext, memo, useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { useDefaults } from '../../app/shared';
import { createPortal } from 'react-dom';
import { useVirtualizer } from '@tanstack/react-virtual';
import Markdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import { useBackend } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import type { Action, SessionView } from '../../backend/contract';
import { ApprovalCard } from '../../components/ApprovalCard';
import { ModelPicker } from '../../components/ModelPicker';
import { TaskProblem } from '../../components/TaskProblem';
import { Atom, Icon, IconButton } from '../../components/ui';
import { contextPrompt, type ComposerContents } from '../home/Context';
import { StopTurn } from './StopTurn';
import { RunStatus } from './RunStatus';
import { ThreadFind } from './ThreadFind';
import { FollowUp } from './FollowUp';
import type { ModelChoice } from '../../domain/generated';
import type { SessionItem } from '../../domain/types';
import { formatNumber, refusalText, useT } from '../../i18n';
import { ActivitySummary, EditSummary, Step, TaskPlan, WorkerStep } from './Activity';
import { historyRows } from './history';
import './conversation.css';
import './run.css';

const elements = ['p', 'strong', 'em', 'pre', 'code', 'ul', 'ol', 'li', 'br', 'a',
  'table', 'thead', 'tbody', 'tr', 'th', 'td'];

// Keep drafts in this window only. Attachment references must never cross sessions.
export const TurnSlot = createContext<HTMLDivElement | null>(null);
export const ThreadDrafts = createContext<Map<string,ComposerContents> | null>(null);

function CopyMessage({ text }: {text:string}) {
  const t = useT();
  const [feedback, set] = useState('');
  useEffect(() => {
    if (!feedback) return;
    const timer = setTimeout(() => set(''), 1500);
    return () => clearTimeout(timer);
  }, [feedback]);
  return <div className="message-copy">
    {feedback && <span className="small" role="status">{feedback}</span>}
    <IconButton small icon="copy" size={14} label={t('nav.copyResponse')} onClick={async () => {
      try { await navigator.clipboard.writeText(text); set(t('nav.copiedText')); }
      catch { set(t('nav.copyFailed')); }
    }}/>
  </div>;
}

// Keep raw HTML as visible text. Links are inert even when the target looks local.
export const Reply = memo(function Reply({ text }: { text: string }) {
  const t = useT();
  if (!/[\n*_`~<>[\]\\|#:]/.test(text)) return <div className="reply"><p>{text}</p></div>;
  return <div className="reply">
    <Markdown remarkPlugins={[remarkGfm]} allowedElements={elements} unwrapDisallowed
      components={{ a: ({ children, href }) => <span>{children}{href && t('session.linkTarget', { url: href })}</span> }}>
      {text}
    </Markdown>
  </div>;
});

type Props = {
  session: SessionView;
  attach?: number;
  sequence?: number;
  onOpen?: (target: string) => void;
  notice?: ReactNode;
  readOnly?: boolean;
  extra?: (item: SessionItem) => ReactNode;
};

function TakeOver({ busy, submit }: { busy: boolean; submit: (mode: 'read' | 'each') => void }) {
  const t = useT();
  const [ask, setAsk] = useState(false);
  return <div className="take-over">
    <p className="small mute">{t('session.release')}</p>
    <div className="actions">
      <label className="small">{t('session.resumeMode')}
        <select className="btn" disabled={busy} value={ask ? 'each' : 'read'}
          onChange={event => setAsk(event.currentTarget.value === 'each')}>
          <option value="read">{t('home.read')}</option>
          <option value="each">{t('home.each')}</option>
        </select>
      </label>
      <button className="btn primary" disabled={busy} onClick={() => submit(ask ? 'each' : 'read')}>
        {t('session.takeOver')}
      </button>
    </div>
  </div>;
}

function Usage({ text }: { text: string }) {
  const percent = text.match(/\b(\d{1,3})%/)?.[1];
  return percent && Number(percent) <= 100
    ? <span className="chat-usage" role="img" aria-label={text} title={text}
        style={{ background: `conic-gradient(var(--ws-muted) ${percent}%, var(--ws-line) 0)` }}/>
    : <span>{text}</span>;
}

export function Conversation({ session, attach, onOpen, extra, notice, readOnly, sequence }: Props) {
  const t = useT();
  const executors = { native: t('home.native'), codex: 'Codex', pi: 'Pi', dsh: 'DSH', all: t('nav.compare') };
  const backend = useBackend();
  const drafts = useContext(ThreadDrafts);
  const draftKey = JSON.stringify([session.previewProject ?? session.project,session.id]);
  const [draft, setDraft] = useState<ComposerContents>(() => drafts?.get(draftKey) ?? {});
  useLayoutEffect(() => {
    if (!drafts) return;
    if (draft.text || draft.files?.length) drafts.set(draftKey,draft);
    else drafts.delete(draftKey);
  }, [draft, drafts, draftKey]);
  const [stopping, stop] = useState(false);
  const [choice, setChoice] = useState<{ modelChoice: ModelChoice; after: number }>();
  const [error, setError] = useState<'session.stale' | 'session.failed' | 'session.undoFiles' | Refused>();
  const [busy, setBusy] = useState(false);
  const [settings, setSettings] = useState(false);
  const pending = useRef(false);
  const input = useRef<HTMLTextAreaElement>(null);
  const composing = useRef(false);
  const revision = useRef(0);
  const list = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);
  const [away, setAway] = useState(false);
  const disclosure = useRef<HTMLElement | null>(null);
  const { id, items, running, queued } = session;
  const control = running && session.who === 'native' ? session.runControl : undefined;
  const token = session.queueToken ? { token: session.queueToken } : {};
  const awaiting = items.some(item => item.kind === 'approval' || item.kind === 'question');
  const saved = session.who === 'native' ? session.modelChoice : undefined;
  const canSwitch = saved && session.canControl && session.previewProject && sequence !== undefined &&
    !running && !queued && !session.queueCount && !awaiting;
  // Never carry a pending change over to another turn or a message sent to a live worker.
  const override = canSwitch && choice?.after === sequence ? choice : undefined;
  const last = items.at(-1);
  const current = running && !awaiting && !session.problem && last?.kind === 'step' && last.icon === 'now' ? last : undefined;
  const rows = useMemo(() => historyRows(items, current ? items.length - 1 : items.length), [items, current]);
  const [match, setMatch] = useState<number>();
  const messages = useMemo(() => rows.map(row => {
    const item = items[row.index];
    return item?.kind === 'user' || item?.kind === 'text' ? item.text : '';
  }), [items,rows]);
  const turns = useMemo(() => {
    const questions = rows.flatMap((row,i) => {
      const item = items[row.index];
      return item?.kind === 'user' ? [{i, text:item.text.slice(0,90)}] : [];
    });
    if (questions.length <= 27) return questions;
    return Array.from({length:27}, (_,i) => questions[Math.round((questions.length - 1) * i / 26)]!);
  }, [rows,items]);
  // Keep disclosures open when scrolling unmounts a virtual row.
  const [expanded, setExpanded] = useState(() => new Set<string | number>());
  const long = rows.length > 100;
  const virtual = useVirtualizer({
    count: rows.length, enabled: long,
    getScrollElement: () => list.current,
    getItemKey: useCallback((index: number) => rows[index]!.key, [rows]),
    estimateSize: index => {
      const start = rows[index]!.index;
      // One line plus bubble padding or the author row, until measured.
      return items[start]?.kind === 'user' ? 58 : items[start - 1]?.kind === 'user' ? 73 : 29;
    },
    gap: 16, overscan: 8,
  });
  const measuredHeight = long ? virtual.getTotalSize() : 0;
  const active = running && !awaiting && !readOnly;
  const turnSlot = useContext(TurnSlot);
  const defaults = useDefaults();
  const queueFirst = active && !!defaults?.queue;
  const key = defaults?.modifiedEnter ? 'Ctrl+Enter' : 'Enter';
  const hint = awaiting ? 'session.pendingHint' : active ? queueFirst ? 'session.queueHint' : 'session.runningHint'
    : items.some(item => item.kind === 'broken' || item.kind === 'recovery') ? 'session.recoveryHint'
    : session.preview ? 'session.previewHint' : 'session.hint';
  const help = awaiting ? t('session.pendingHelp') : queueFirst || defaults?.modifiedEnter
    ? t(queueFirst ? 'settings.queueHelp' : active ? 'settings.runningHelp' : 'settings.sendHelp', { key })
    : t(active ? 'session.runningHelp' : 'session.help');

  // Wait for virtual rows to be measured before scrolling to the new content.
  const layout = long ? measuredHeight : expanded;
  useLayoutEffect(() => {
    const el = list.current;
    if (!el) return;
    const group = disclosure.current;
    disclosure.current = null;
    if (group && el.contains(group)) {
      group.scrollIntoView?.({ block: group.offsetHeight > el.clientHeight ? 'start' : 'nearest' });
      pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 32;
    } else if (pinned.current) el.scrollTop = el.scrollHeight;
  }, [items, queued, t, layout]);

  useLayoutEffect(() => {
    const el = list.current;
    if (!el || typeof ResizeObserver === 'undefined') return;
    // Keep the current step visible as a multiline draft grows, unless the reader scrolled up.
    let width = el.clientWidth;
    const observer = new ResizeObserver(() => {
      // Refresh estimates when pinned. While reading earlier messages, let
      // rows remeasure in place so a width change preserves the scroll anchor.
      if (long && pinned.current && width !== el.clientWidth) virtual.measure();
      width = el.clientWidth;
      if (pinned.current) el.scrollTop = el.scrollHeight;
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [long, virtual]);

  const act = useCallback(async (action: Action) => {
    if (pending.current) return;
    const submitted = revision.current;
    pending.current = true;
    setBusy(true);
    setError(undefined);
    try {
      const result = await backend.act(action);
      if (result.kind !== 'done') {
        if (action.type === 'message' && action.modelChoice && result.kind === 'refused' &&
            result.reason.code === 'images_unsupported') setChoice(undefined);
        setError(result.kind === 'refused' ? result : 'session.stale');
      } else if ((action.type === 'message' || action.type === 'undo') && submitted === revision.current) {
        setDraft({});
        input.current?.focus();
      }
    } catch {
      setError('session.failed');
    } finally {
      pending.current = false;
      setBusy(false);
    }
  }, [backend]);

  useEffect(() => {
    if (!running) stop(false);
  }, [running, id]);

  useEffect(() => {
    if (!active && !settings) return;
    function interrupt(event: KeyboardEvent) {
      if (event.key !== 'Escape' || event.defaultPrevented || event.repeat || event.isComposing
          || event.keyCode === 229 || composing.current || list.current?.closest('[inert]') || document.querySelector('dialog[open]')) return;
      event.preventDefault();
      if (settings) { setSettings(false); return; }
      stop(true);
    }
    // Dismiss the disclosure before a pending approval can handle Escape on the window.
    if (settings) {
      document.addEventListener('keydown', interrupt);
      return () => document.removeEventListener('keydown', interrupt);
    }
    window.addEventListener('keydown', interrupt);
    return () => window.removeEventListener('keydown', interrupt);
  }, [active, settings]);

  function send(queue: boolean) {
    if (!draft.text?.trim() || awaiting || composing.current) return;
    pinned.current = true;
    const text = contextPrompt(draft.text, draft);
    if (session.canControl && !draft.pasted && /^\/undo(?:\s|$)/.test(text)) {
      if (draft.files?.length) { setError('session.undoFiles'); return; }
      const number = /^\/undo\s+([1-9]\d*)$/.exec(text)?.[1];
      if (running || sequence === undefined || !number || !session.checkpoint || Number(number) > session.checkpoint) {
        setError('session.stale');
        return;
      }
      void act({ type: 'undo', id, message: Number(number), after: sequence });
      return;
    }
    void act({ type: 'message', id, queue, text, ...(!queue && override),
      ...(session.canControl && draft.pasted && { pasted: true }) });
  }

  function renderItem(item: SessionItem, index: number) {
    switch (item.kind) {
      case 'user': return <div className="chat-user">
        {item.quote && <div className="step-line"><Icon name={item.quote.icon}/>{item.quote.label}</div>}
        {item.text}
      </div>;
      case 'by': return <div className="chat-author"><Icon name="agent" size={23}/>{item.who}</div>;
      case 'earlier': return <p className="chat-earlier mute small">{item.text}</p>;
      case 'text': return <Reply text={item.text}/>;
      case 'progress': return <WorkerStep item={item}/>;
      case 'step': return <Step item={item} onOpen={onOpen}/>;
      case 'approval': return <ApprovalCard inline key={item.request.id + item.request.digest} request={item.request}/>;
      case 'question': return <Question key={item.request + item.digest} item={item} busy={busy}
        answer={text => act({ type: 'answer', id, request: item.request, digest: item.digest, text })}/>;
      case 'broken': return extra?.(item) ?? <p>{item.run.title}</p>;
      case 'recovery': return extra?.(item) ?? <p>{item.recovery.title}</p>;
      case 'memory': return <section className="chat-memory">
        <details>
          <summary><Icon name="stack" size={17}/>{t('session.projectMemory')}<Icon name="right" size={14}/></summary>
          <p className="small mute">{item.used}</p>
        </details>
        <p>{item.text}</p>
        {!readOnly && <div className="actions small">
          <button disabled={busy} onClick={() => act({ type: 'skipMemory', id, index })}>{t('session.skipMemory')}</button>
          <button onClick={() => {
            revision.current++;
            setDraft(previous => ({ ...previous, pasted: true,
              text: (previous.text ? previous.text + '\n' : '') + t('session.correction', { text: item.text }) }));
            input.current?.focus();
          }}>{t('session.correctMemory')}</button>
        </div>}
      </section>;
    }
  }

  function author(index: number) {
    const kind = items[index]?.kind;
    if (kind === 'user' || kind === 'earlier' || kind === 'by') return null;
    const previous = items[index - 1];
    if (previous && previous.kind !== 'user' && previous.kind !== 'earlier') return null;
    return <div className="chat-author sr">
      {session.who === 'native' ? <><Atom size={25}/>iEvolve</> : <><Icon name="agent" size={23}/>{executors[session.who]}</>}
    </div>;
  }

  function toggleActivity(key: string | number, button: HTMLButtonElement) {
    // Growing a measured row must not pull its disclosure above the viewport.
    disclosure.current = button.parentElement;
    setExpanded(previous => {
      const next = new Set(previous);
      if (!next.delete(key)) next.add(key);
      return next;
    });
  }

  function renderRow({ index, key, activity, edits }: typeof rows[number]) {
    const item = items[index]!;
    return <>
      {author(index)}
      {activity ? <ActivitySummary activity={activity} onOpen={onOpen}
        expanded={expanded.has(key)} toggle={button => toggleActivity(key, button)}/>
        : edits ? <EditSummary edits={edits} onOpen={onOpen}/> : renderItem(item, index)}
      {(item.kind === 'text' || item.kind === 'user') && <CopyMessage text={item.text}/>}
    </>;
  }

  function history() {
    if (long) return <div style={{ position: 'relative', height: measuredHeight }}>
      {virtual.getVirtualItems().map(row => <div key={row.key} data-index={row.index} ref={virtual.measureElement}
        data-match={match === row.index || undefined}
        className={'chat-entry entry-' + items[rows[row.index]!.index]!.kind} style={{ position: 'absolute', top: 0, width: '100%', marginTop: 0, transform: `translateY(${row.start}px)` }}>
        {renderRow(rows[row.index]!)}
      </div>)}
    </div>;
    return rows.map((row,i) => <div className={'chat-entry entry-' + items[row.index]!.kind} key={row.key} data-match={match === i || undefined}>
      {renderRow(row)}
    </div>);
  }

  const command = session.commands.find(row => row.state === 'now');
  const showPlan = !awaiting && !session.problem && (!!session.plan?.length ||
    (running && !!session.criteria.length && (items.some(item => item.kind === 'step') || session.canControl !== undefined)));
  const showProceed = session.canControl && session.canProceed && !running && !awaiting && !session.problem && sequence !== undefined;
  const showUndo = session.canControl && !running && !!session.checkpoint;

  return <section className="conversation" aria-label={t('nav.session')}>
    {turnSlot && active && createPortal(<>
      <IconButton icon="memory" size={13} label={t('session.activeTask')} onClick={() => {
        if (list.current) list.current.scrollTop = list.current.scrollHeight;
        list.current?.focus({preventScroll:true});
      }}/>
      <IconButton icon="stop" size={15} label={t('session.interrupt') + ' · Esc'} disabled={busy}
        aria-haspopup="dialog" onClick={() => stop(true)}/>
    </>,turnSlot)}
    <ThreadFind messages={messages} locate={i => {
      setMatch(i);
      if (i === undefined) return;
      pinned.current = false;
      if (long) virtual.scrollToIndex(i,{align:'center'});
      else list.current?.querySelectorAll('.chat-entry')[i]?.scrollIntoView({block:'center'});
    }}/>
    {turns.length > 2 && <div className="thread-index">
      {turns.map(({i,text},at) => <button key={i} tabIndex={at === 0 ? 0 : -1} aria-label={text || t('nav.chats')}
        onKeyDown={e => {
          if (!['ArrowDown','ArrowUp','Home','End'].includes(e.key)) return;
          e.preventDefault();
          const next = e.key === 'Home' ? 0 : e.key === 'End' ? turns.length - 1 : at + (e.key === 'ArrowDown' ? 1 : -1);
          e.currentTarget.parentElement?.querySelectorAll('button')[next]?.focus();
        }}
        onClick={() => {
          pinned.current = false;
          if (long) virtual.scrollToIndex(i,{align:'start'});
          else list.current?.querySelectorAll('.chat-entry')[i]?.scrollIntoView({block:'start'});
        }}><span className="clip" data-preview={text}/></button>)}
    </div>}
    {stopping && (running || session.canInterrupt) && <StopTurn task={session.name} cancel={() => stop(false)}
      confirm={() => { stop(false); void act({ type: 'interrupt', id }); }}/>}
    <div ref={list} className="chat-log scroll" role="log" aria-label={t('session.history')} tabIndex={0}
      onScroll={e => {
        const el = e.currentTarget;
        pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 32;
        setAway(!pinned.current);
      }}>
      <div className="chat-content">
        {history()}
        {(showPlan || showProceed) && <TaskPlan session={session}>
          {showProceed && <footer>
            <p>{t('approval.planOnly')}</p>
            <button className="tool-btn" disabled={busy} onClick={() => input.current?.focus()}>
              <Icon name="edit" size={15}/>{t('session.revisePlan')}
            </button>
            <button className="btn primary" disabled={busy} onClick={() => act({ type: 'proceed', id, after: sequence })}>
              {t('approval.reviewPlan')}
            </button>
          </footer>}
        </TaskPlan>}
        {!awaiting && !session.problem && <RunStatus session={session} onOpen={onOpen}>
          {current ? <Step item={current} onOpen={onOpen}/> : active && command &&
            <Step item={{ kind: 'step', icon: 'now', text: t('session.working'),
              open: session.tabs.includes('term') ? 'term' : undefined }} command={command.cmd} onOpen={onOpen}/>}
        </RunStatus>}
        {notice}
      </div>
      {session.problem && <div className="chat-content"><TaskProblem problem={session.problem} model={session.who === 'native' ? session.hint : undefined}
        project={session.previewProject}
        changes={session.files.length && session.tabs.includes('diff') && onOpen ? () => onOpen('diff') : undefined}
        busy={busy} review={session.tabs.includes('check') && onOpen ? () => onOpen('check') : undefined}
        respond={sequence === undefined ? undefined : choice =>
          void act({ type: 'recoverTask', id, after: sequence, choice })}/></div>}
    </div>
    {away && <div className="jump-latest">
      <IconButton icon="down" label={t('nav.jumpBottom')} onClick={() => {
        if (list.current) list.current.scrollTop = list.current.scrollHeight;
        list.current?.focus({preventScroll:true});
      }}/>
    </div>}
    {readOnly && session.canTakeOver && sequence !== undefined && !running && <div className="chat-bottom">
      {error && <p role="alert" className="small c-bad">{typeof error === 'string' ? t(error) : refusalText(t, error.reason)}</p>}
      <TakeOver key={id} busy={busy} submit={mode => void act({ type: 'takeOver', id, after: sequence, mode })}/>
    </div>}
    {readOnly && (session.who !== 'native' || session.canInterrupt) && <div className="chat-bottom actions small">
      <span className="grow">{executors[session.who]}</span>
      {error && <p role="alert">{typeof error === 'string' ? t(error) : refusalText(t, error.reason)}</p>}
      {session.canInterrupt && <IconButton label={t('session.interrupt')} icon="stop" disabled={busy} aria-haspopup="dialog" onClick={() => stop(true)}/>}
    </div>}
    {!readOnly && <div className="chat-bottom">
      {session.filesOnly && session.who === 'native' && session.mode === 'each' &&
        <p className="small mute">{t('native.fileReviewHint')}</p>}
      {error && <p role="alert" className="c-bad small">{typeof error === 'string' ? t(error) : refusalText(t, error.reason)}</p>}
      {settings && <section className="chat-settings scroll small" tabIndex={0} aria-label={t('session.execution')}>
        <b>{executors[session.who]} · {t(`home.${session.mode}`)}</b>
        {session.who === 'native' && session.canControl && session.hint && <p>{session.hint}</p>}
        {session.scope.map(({ icon, text }, i) => <p key={i}><Icon name={icon} size={16}/>{text}</p>)}
        {session.usage && <p>{session.usage}</p>}
        <p>{help}</p>
      </section>}
      {session.planning && <div className="chat-actions actions"><span className="chip small">{t('home.task')}</span></div>}
      {queued && <div className="chat-queue small">
        <Icon name="clock" size={15}/>
        <span className="mute">{t('session.queued')} {!!session.queueCount && formatNumber(session.queueCount)}</span><span className="grow scroll" tabIndex={0}>{queued}</span>
        <button className="tool-btn" disabled={busy || awaiting} onClick={() => act({ type: 'queue', id, send: true, ...token })}>{t('session.sendNow')}</button>
        <IconButton icon="close" label={t('session.cancelQueue')} small disabled={busy} onClick={() => act({ type: 'queue', id, send: false, ...token })}/>
      </div>}
      {control && (control.phase !== 'requested' || awaiting || session.problem) && <div className="chat-queue small chat-control">
        <span role="status" className="grow">{t(control.phase === 'running' ? 'session.pauseHelp'
          : control.phase === 'requested' ? 'session.pausing' : 'session.paused')}</span>
        {control.phase !== 'requested' && <button type="button" className="tool-btn" disabled={busy}
          onClick={() => act(control.phase === 'running'
            ? { type: 'pauseRun', id, token: control.token }
            : { type: 'resumeRun', id, token: control.token })}>
          {t(control.phase === 'running' ? 'session.pauseRun' : 'session.resumeRun')}
        </button>}
      </div>}
      <FollowUp session={session} attach={attach} live={sequence !== undefined} input={input} composing={composing}
        undo={showUndo ? () => {
          revision.current++;
          setDraft({ text: '/undo ' + session.checkpoint });
          input.current?.focus();
        } : undefined}
        busy={busy} awaiting={awaiting} queueFirst={queueFirst} settings={settings}
        hint={t(hint, { key })} help={help} executor={executors[session.who]} onOpen={onOpen}
        toggle={() => setSettings(!settings)} stop={() => stop(true)} submit={send}
        draft={draft} change={next => { revision.current++; setDraft(next); }}
        model={saved && <ModelPicker session={{ saved, project: session.previewProject }} fallback={saved.model}
          selection={override?.modelChoice ?? saved} disabled={busy || !canSwitch}
          onChange={modelChoice => setChoice(modelChoice && sequence !== undefined &&
            (modelChoice.model !== saved.model || modelChoice.effort !== saved.effort)
            ? { modelChoice, after: sequence } : undefined)}/>}/>
      <span id="chat-help" className="sr">{help}</span>
      {settings && <div className="chat-meta">
        <span className="chat-project" title={session.project}><Icon name="folder" size={16}/><span className="clip">{session.project}</span></span>
        <span className="chat-local"><Icon name="desk" size={16}/>{t('session.local')}</span>
        <span className="chat-runtime">
          <button aria-expanded={settings} onClick={() => setSettings(!settings)}>
            {saved ? executors[session.who] : t('session.executionDetails')}<Icon name="down" size={13}/>
          </button>
          {session.usage && <><Usage text={session.usage}/><span className="clip">{session.usage}</span></>}
        </span>
      </div>}
    </div>}
  </section>;
}

function Question({ item, busy, answer }: {
  item: Extract<SessionItem, { kind: 'question' }>;
  busy: boolean;
  answer: (text: string | null) => void;
}) {
  const t = useT();
  const [text, setText] = useState('');
  return <section className="approval-card card chat-question">
    <h2 className="h2">{t('approval.question')}</h2>
    <p className="small mute">{t('approval.requestId')} · <code>{item.request}</code></p>
    <p>{item.question}</p>
    <p className="small mute">{t('approval.answerOnly')}</p>
    <div className="actions question-options">
      {item.options.map((option, index) => <button key={index} disabled={busy} className="btn" onClick={() => answer(option)}>{option}</button>)}
    </div>
    <div className="actions question-options">
      <input className="grow" aria-label={t('approval.reply')} value={text} disabled={busy}
        onChange={event => setText(event.target.value)}/>
      <button className="btn" disabled={busy || !text.trim()} onClick={() => answer(text)}>{t('approval.reply')}</button>
      <button className="btn" disabled={busy} onClick={() => answer(null)}>{t('approval.skip')}</button>
    </div>
  </section>;
}
