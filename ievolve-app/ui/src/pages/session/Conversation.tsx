import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { sendShortcut, useDefaults } from '../../app/shared';
import { useVirtualizer } from '@tanstack/react-virtual';
import Markdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import { useBackend } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import type { Action, SessionView } from '../../backend/contract';
import { ApprovalCard } from '../../components/ApprovalCard';
import { TaskProblem } from '../../components/TaskProblem';
import { Icon, IconButton, Mark } from '../../components/ui';
import type { SessionItem } from '../../domain/types';
import { formatNumber, refusalText, useT } from '../../i18n';
import './conversation.css';

const elements = ['p', 'strong', 'em', 'pre', 'code', 'ul', 'ol', 'li', 'br', 'a',
  'table', 'thead', 'tbody', 'tr', 'th', 'td'];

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
  sequence?: number;
  onOpen?: (target: string) => void;
  notice?: ReactNode;
  readOnly?: boolean;
  extra?: (item: SessionItem) => ReactNode;
};

function Step({ item, onOpen }: { item: Extract<SessionItem, { kind: 'step' }>; onOpen: Props['onOpen'] }) {
  const [expanded, setExpanded] = useState(false);
  const { icon, detail, open } = item;
  const content = <>
    {icon === 'eye' || icon === 'edit' ? <Icon name={icon} size={15}/> : <Mark kind={icon} label/>}
    <span>{item.text.split(/(`[^`]+`)/).map((part, i) =>
      i % 2 ? <code key={i}>{part.slice(1, -1)}</code> : part)}</span>
    {item.add != null && <span className="stat"><span className="c-ok">+{formatNumber(item.add)}</span><span className="c-bad">−{formatNumber(item.del ?? 0)}</span></span>}
    {item.tail && <span className="small mute">{item.tail}</span>}
    {detail && <Icon name={expanded ? 'down' : 'right'} size={14}/>}
  </>;
  return <div className="chat-step" data-step={icon}>
    {detail || (open && onOpen)
      ? <button className="step-line" aria-expanded={detail ? expanded : undefined}
          onClick={() => detail ? setExpanded(!expanded) : open && onOpen?.(open)}>{content}</button>
      : <div className="step-line">{content}</div>}
    {expanded && <pre className="mono">{detail?.join('\n')}</pre>}
  </div>;
}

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

export function Conversation({ session, onOpen, extra, notice, readOnly, sequence }: Props) {
  const t = useT();
  const executors = { native: t('home.native'), codex: 'Codex', pi: 'Pi', dsh: 'DSH', all: t('nav.compare') };
  const backend = useBackend();
  const [draft, setDraft] = useState('');
  const [error, setError] = useState<'session.stale' | 'session.failed' | Refused>();
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  const input = useRef<HTMLTextAreaElement>(null);
  const composing = useRef(false);
  const pasted = useRef(false);
  const revision = useRef(0);
  const list = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);
  const { id, items, running, queued } = session;
  const token = session.queueToken ? { token: session.queueToken } : {};
  const awaiting = items.some(item => item.kind === 'approval' || item.kind === 'question');
  const long = items.length > 100;
  const virtual = useVirtualizer({
    count: items.length, enabled: long,
    getScrollElement: () => list.current,
    estimateSize: index => items[index]?.kind === 'user' ? 45 : 25,
    gap: 14, overscan: 8,
  });
  const active = running && !awaiting && !readOnly;
  const defaults = useDefaults();
  const queueFirst = active && !!defaults?.queue;
  const hint = awaiting ? 'session.pendingHint' : active ? 'session.runningHint'
    : items.some(item => item.kind === 'broken' || item.kind === 'recovery') ? 'session.recoveryHint'
    : session.preview ? 'session.previewHint' : 'session.hint';

  useLayoutEffect(() => {
    const el = list.current;
    if (el && pinned.current) el.scrollTop = el.scrollHeight;
  }, [items, queued, t]);

  const act = useCallback(async (action: Action) => {
    if (pending.current) return;
    const submitted = revision.current;
    pending.current = true;
    setBusy(true);
    setError(undefined);
    try {
      const result = await backend.act(action);
      if (result.kind !== 'done') {
        setError(result.kind === 'refused' ? result : 'session.stale');
      } else if ((action.type === 'message' || action.type === 'undo') && submitted === revision.current) {
        pasted.current = false;
        setDraft('');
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
    if (!active) return;
    function interrupt(event: KeyboardEvent) {
      if (event.key !== 'Escape' || event.defaultPrevented || event.repeat || event.isComposing
          || event.keyCode === 229 || composing.current || document.querySelector('dialog[open]')) return;
      event.preventDefault();
      void act({ type: 'interrupt', id });
    }
    window.addEventListener('keydown', interrupt);
    return () => window.removeEventListener('keydown', interrupt);
  }, [active, act, id]);

  function send(queue: boolean) {
    if (!draft.trim() || awaiting || composing.current) return;
    pinned.current = true;
    const text = draft.trim();
    if (session.canControl && !pasted.current && /^\/undo(?:\s|$)/.test(text)) {
      const number = /^\/undo\s+([1-9]\d*)$/.exec(text)?.[1];
      if (running || sequence === undefined || !number || !session.checkpoint || Number(number) > session.checkpoint) {
        setError('session.stale');
        return;
      }
      void act({ type: 'undo', id, message: Number(number), after: sequence });
      return;
    }
    void act({ type: 'message', id, queue, text, ...(session.canControl && pasted.current && { pasted: true }) });
  }

  function renderItem(item: SessionItem, index: number) {
    switch (item.kind) {
      case 'user': return <div className="chat-user">
        {item.quote && <div className="step-line"><Icon name={item.quote.icon}/>{item.quote.label}</div>}
        {item.text}
      </div>;
      case 'by': return <div className="step-line"><Icon name="agent"/>{item.who}</div>;
      case 'earlier': return <p className="chat-earlier mute small">{item.text}</p>;
      case 'text': return <Reply text={item.text}/>;
      case 'step': return <Step item={item} onOpen={onOpen}/>;
      case 'approval': return <ApprovalCard key={item.request.id} request={item.request}/>;
      case 'question': return <Question key={item.request} item={item} busy={busy}
        answer={text => act({ type: 'answer', id, request: item.request, digest: item.digest, text })}/>;
      case 'broken': return extra?.(item) ?? <p>{item.run.title}</p>;
      case 'recovery': return extra?.(item) ?? <p>{item.recovery.title}</p>;
      case 'memory': return <div className="chat-memory card gold">
        <Mark kind="mem" label/>
        <div className="grow">
          <p>{item.text}</p>
          <p className="small mute">{item.used}</p>
          <div className="actions">
            <button className="link gold" disabled={busy} onClick={() => act({ type: 'skipMemory', id, index })}>{t('session.skipMemory')}</button>
            <button className="link gold" onClick={() => {
              revision.current++;
              setDraft(previous => (previous ? previous + '\n' : '') + t('session.correction', { text: item.text }));
              input.current?.focus();
            }}>{t('session.correctMemory')}</button>
          </div>
        </div>
      </div>;
    }
  }

  return <section className="conversation" aria-label={t('nav.session')}>
    <div ref={list} className="chat-log scroll" role="log" aria-label={t('session.history')} tabIndex={0}
      onScroll={e => {
        const el = e.currentTarget;
        pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 32;
      }}>
      {long ? <div className="chat-content" style={{ position: 'relative', height: virtual.getTotalSize() }}>
        {virtual.getVirtualItems().map(row => <div key={row.key} data-index={row.index} ref={virtual.measureElement}
          className="chat-entry" style={{ position: 'absolute', top: 0, width: '100%', marginTop: 0, transform: `translateY(${row.start}px)` }}>
          {renderItem(items[row.index]!, row.index)}
        </div>)}
      </div> : <div className="chat-content">{items.map((item, index) => (
        <div className={'chat-entry entry-' + item.kind} key={index}>{renderItem(item, index)}</div>
      ))}{notice}</div>}
      {session.problem && <div className="chat-content"><TaskProblem problem={session.problem}
        busy={busy} review={session.tabs.includes('check') && onOpen ? () => onOpen('check') : undefined}
        respond={sequence === undefined ? undefined : choice =>
          void act({ type: 'recoverTask', id, after: sequence, choice })}/></div>}
    </div>
    {readOnly && session.canTakeOver && sequence !== undefined && !running && <div className="chat-bottom">
      {error && <p role="alert" className="small c-bad">{typeof error === 'string' ? t(error) : refusalText(t, error.reason)}</p>}
      <TakeOver key={id} busy={busy} submit={mode => void act({ type: 'takeOver', id, after: sequence, mode })}/>
    </div>}
    {readOnly && (session.who !== 'native' || session.canInterrupt) && <div className="chat-bottom actions small">
      <span className="grow">{executors[session.who]}</span>
      {error && <p role="alert">{typeof error === 'string' ? t(error) : refusalText(t, error.reason)}</p>}
      {session.canInterrupt && <IconButton label={t('session.interrupt')} icon="stop" disabled={busy} onClick={() => act({ type: 'interrupt', id })}/>}
    </div>}
    {!readOnly && <div className="chat-bottom">
      {error && <p role="alert" className="c-bad small">{typeof error === 'string' ? t(error) : refusalText(t, error.reason)}</p>}
      {queued && <div className="chat-queue small">
        <span className="mute">{t('session.queued')} {session.queueCount && formatNumber(session.queueCount)}</span><span className="grow scroll">{queued}</span>
        <button className="tool-btn" disabled={busy || awaiting} onClick={() => act({ type: 'queue', id, send: true, ...token })}>{t('session.sendNow')}</button>
        <IconButton icon="close" label={t('session.cancelQueue')} small disabled={busy} onClick={() => act({ type: 'queue', id, send: false, ...token })}/>
      </div>}
      <div className="chat-box">
        <textarea aria-label={t('session.message')} value={draft} rows={2} disabled={awaiting}
          aria-describedby="chat-help" placeholder={t(hint)}
          onCompositionStart={() => { composing.current = true; }}
          onCompositionEnd={() => { composing.current = false; }}
          onPaste={() => { revision.current++; pasted.current = true; }}
          onChange={e => {
            revision.current++;
            if (!e.target.value) pasted.current = false;
            setDraft(e.target.value);
          }}
          ref={input} onKeyDown={e => {
            if (e.nativeEvent.isComposing || composing.current || e.nativeEvent.keyCode === 229 ||
                !sendShortcut(e, e.key === 'Enter' && defaults?.modifiedEnter)) return;
            if (e.key === 'Enter' || (e.key === 'Tab' && active && draft.trim())) {
              e.preventDefault();
              if (!e.repeat) send(e.key === 'Tab' ? !queueFirst : queueFirst);
            }
          }}/>
        <div className="chat-tools small">
          <Icon name="shield" size={16}/><span>{t(`home.${session.mode}`)}</span>
          {session.planning && <span className="chip small">{t('home.task')}</span>}
          {session.canControl && session.canProceed && !running && sequence !== undefined &&
            <button className="tool-btn" disabled={busy} onClick={() => act({ type: 'proceed', id, after: sequence })}>
              {t('approval.reviewPlan')}
            </button>}
          {session.canControl && !running && session.checkpoint &&
            <button className="tool-btn" disabled={busy}
              onClick={() => {
                revision.current++;
                pasted.current = false;
                setDraft('/undo ' + session.checkpoint);
                input.current?.focus();
              }}>
              /undo {session.checkpoint}
            </button>}
          <span className="grow"/><span>{executors[session.who]}</span>
          {active && <IconButton label={t('session.interrupt')} icon="stop" disabled={busy} onClick={() => act({ type: 'interrupt', id })}/>}
          <button className="send" aria-label={t(queueFirst ? 'settings.queue' : 'session.send')} disabled={busy || awaiting || !draft.trim()} onClick={() => send(queueFirst)}>
            <Icon name="up" size={19} width={2}/>
          </button>
        </div>
      </div>
      <div className="chat-help small mute">
        <span id="chat-help">{awaiting ? t('session.pendingHelp') : queueFirst || defaults?.modifiedEnter
          ? t(queueFirst ? 'settings.queueHelp' : active ? 'settings.runningHelp' : 'settings.sendHelp', { key: defaults?.modifiedEnter ? 'Ctrl+Enter' : 'Enter' })
          : t(active ? 'session.runningHelp' : 'session.help')}</span>
        <span>{session.usage}</span>
      </div>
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
  return <section className="approval-card card">
    <h2 className="h2">{t('approval.question')}</h2>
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
