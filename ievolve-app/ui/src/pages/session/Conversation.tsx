import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import Markdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import { useBackend } from '../../backend/context';
import type { Action, SessionView } from '../../backend/contract';
import { ApprovalCard } from '../../components/ApprovalCard';
import { Icon, IconButton, Mark } from '../../components/ui';
import type { SessionItem } from '../../domain/types';
import './conversation.css';

const executors = { native: '原生内核', codex: 'Codex', dsh: 'DSH', all: '几家对比' };
const modes = { read: '只读', auto: '在授权内自动', each: '每次都问' };
const elements = ['p', 'strong', 'em', 'pre', 'code', 'ul', 'ol', 'li', 'br', 'a',
  'table', 'thead', 'tbody', 'tr', 'th', 'td'];

// Keep raw HTML as visible text. Links are inert even when the target looks local.
export const Reply = memo(function Reply({ text }: { text: string }) {
  if (!/[\n*_`~<>[\]\\|#:]/.test(text)) return <div className="reply"><p>{text}</p></div>;
  return <div className="reply">
    <Markdown remarkPlugins={[remarkGfm]} allowedElements={elements} unwrapDisallowed
      components={{ a: ({ children, href }) => <span>{children}{href && <>（{href}）</>}</span> }}>
      {text}
    </Markdown>
  </div>;
});

type Props = {
  session: SessionView;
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
    {item.add != null && <span className="stat"><span className="c-ok">+{item.add}</span><span className="c-bad">−{item.del ?? 0}</span></span>}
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

export function Conversation({ session, onOpen, extra, notice, readOnly }: Props) {
  const backend = useBackend();
  const [draft, setDraft] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  const input = useRef<HTMLTextAreaElement>(null);
  const composing = useRef(false);
  const list = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);
  const { id, items, running, queued } = session;
  const awaiting = items.some(item => item.kind === 'approval');
  const long = items.length > 100;
  const virtual = useVirtualizer({
    count: items.length, enabled: long,
    getScrollElement: () => list.current,
    estimateSize: index => items[index]?.kind === 'user' ? 45 : 25,
    gap: 14, overscan: 8,
  });
  const active = running && !awaiting && !readOnly;

  useLayoutEffect(() => {
    const el = list.current;
    if (el && pinned.current) el.scrollTop = el.scrollHeight;
  }, [items, queued]);

  const act = useCallback(async (action: Action) => {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setError('');
    try {
      const result = await backend.act(action);
      if (result.kind !== 'done') {
        setError(result.kind === 'refused' ? result.reason : '会话已变更，请重试');
      } else if (action.type === 'message') {
        setDraft(current => current.trim() === action.text ? '' : current);
        input.current?.focus();
      }
    } catch {
      setError('操作失败，请重试');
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
    void act({ type: 'message', id, queue, text: draft.trim() });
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
      case 'approval': return <ApprovalCard request={item.request}/>;
      case 'broken': return extra?.(item) ?? <p>{item.run.title}</p>;
      case 'recovery': return extra?.(item) ?? <p>{item.recovery.title}</p>;
      case 'memory': return <div className="chat-memory card gold">
        <Mark kind="mem" label/>
        <div className="grow">
          <p>{item.text}</p>
          <p className="small mute">{item.used}</p>
          <div className="actions">
            <button className="link gold" disabled={busy} onClick={() => act({ type: 'skipMemory', id, index })}>这次不适用</button>
            <button className="link gold" onClick={() => {
              setDraft(previous => (previous ? previous + '\n' : '') + '请更正这条记忆：“' + item.text + '”\n现在的说法是');
              input.current?.focus();
            }}>说法变了，改一下</button>
          </div>
        </div>
      </div>;
    }
  }

  return <section className="conversation" aria-label="会话">
    <div ref={list} className="chat-log scroll" role="log" aria-label="对话记录" tabIndex={0}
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
    </div>
    {!readOnly && <div className="chat-bottom">
      {error && <p role="alert" className="c-bad small">{error}</p>}
      {queued && <div className="chat-queue small">
        <span className="mute">做完后</span><span className="grow scroll">{queued}</span>
        <button className="tool-btn" disabled={busy} onClick={() => act({ type: 'queue', id, send: true })}>现在就说</button>
        <IconButton icon="close" label="取消排队" small disabled={busy} onClick={() => act({ type: 'queue', id, send: false })}/>
      </div>}
      <div className="chat-box">
        <textarea aria-label="追加消息" value={draft} rows={2} disabled={awaiting}
          aria-describedby="chat-help" placeholder={awaiting ? '请先处理上面的请求' : session.hint}
          onCompositionStart={() => { composing.current = true; }}
          onCompositionEnd={() => { composing.current = false; }}
          onChange={e => setDraft(e.target.value)}
          ref={input} onKeyDown={e => {
            if (e.nativeEvent.isComposing || composing.current || e.nativeEvent.keyCode === 229 ||
                e.shiftKey || e.altKey || e.ctrlKey || e.metaKey) return;
            if (e.key === 'Enter' || (e.key === 'Tab' && active && draft.trim())) {
              e.preventDefault();
              if (!e.repeat) send(e.key === 'Tab');
            }
          }}/>
        <div className="chat-tools small">
          <Icon name="shield" size={16}/><span>{modes[session.mode]}</span>
          <span className="grow"/><span>{executors[session.who]}</span>
          {active && <IconButton label="中断" icon="stop" disabled={busy} onClick={() => act({ type: 'interrupt', id })}/>}
          <button className="send" aria-label="发送" disabled={busy || awaiting || !draft.trim()} onClick={() => send(false)}>
            <Icon name="up" size={19} width={2}/>
          </button>
        </div>
      </div>
      <div className="chat-help small mute">
        <span id="chat-help">{awaiting ? '等待你决定' : active ? '回车插话，Tab 排到做完后，Esc 停下' : '回车发送，Shift + 回车换行'}</span>
        <span>{session.usage}</span>
      </div>
    </div>}
  </section>;
}
