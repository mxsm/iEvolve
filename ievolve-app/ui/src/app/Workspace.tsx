import { Activity, useContext, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { ChatOptions } from './ChatActions';
import { BrowserDock } from './BrowserDock';
import { createPortal } from 'react-dom';
import type { SessionView } from '../backend/contract';
import { Icon, IconButton, Menu } from '../components/ui';
import type { SessionItem } from '../domain/types';
import { useT } from '../i18n';
import { canNavigate, chordOf, useBindings } from './shortcuts';
import { Inspector } from '../pages/panel/Inspector';
import { Panel, sessionTabs } from '../pages/panel/Panel';
import { Conversation } from '../pages/session/Conversation';

type Props = {
  session: SessionView;
  toolbar: HTMLElement | null;
  sequence?: number;
  scene?: string;
  initialPanel?: 'review' | 'check';
  readOnly?: boolean;
  notice?: ReactNode;
  extra?: (item: SessionItem, open: (tab: string) => void) => ReactNode;
};

function ShareChat({ session }: {session:SessionView}) {
  const t = useT();
  const title = useContext(ChatOptions).get(session.id)?.alias ?? session.name;
  const [status, setStatus] = useState('');
  useEffect(() => {
    if (!status) return;
    const timer = setTimeout(() => setStatus(''), 2000);
    return () => clearTimeout(timer);
  }, [status]);
  async function copy(titleOnly: boolean) {
    const content = titleOnly ? title : session.items.flatMap(item =>
      item.kind === 'user' || item.kind === 'text' ? [item.text] : []).join('\n\n');
    try {
      await navigator.clipboard.writeText(content);
      setStatus(t('nav.copiedText'));
    } catch { setStatus(t('nav.copyFailed')); }
  }
  return <div className="chat-share">
    {status && <span role="status" className="small">{status}</span>}
    <Menu label={t('nav.share')} className="icon-btn" trigger={<Icon name="share" size={16}/>} placement="down" align="right">
      {close => <>
        <button role="menuitem" onClick={() => { close(); void copy(true); }}>{t('nav.copyTitle')}</button>
        <button role="menuitem" disabled={!session.items.some(item => item.kind === 'text' || item.kind === 'user')}
          onClick={() => { close(); void copy(false); }}>{t('nav.copyChat')}</button>
      </>}
    </Menu>
  </div>;
}

export function Workspace({ session, toolbar, sequence, scene, initialPanel, readOnly, notice, extra }: Props) {
  const t = useT();
  const browser = useContext(BrowserDock);
  // A preview or a focused diff should open directly in its detail view.
  const requested = initialPanel && sessionTabs(session).includes(initialPanel === 'review' ? 'diff' : 'check') ? initialPanel : undefined;
  const initial = requested ?? (session.preview && sequence === undefined ? 'preview' :
    scene === 'large' || scene === 'unsafe' ? 'diff' : 'summary');
  const [details, setDetails] = useState(false);
  const [attach, setAttach] = useState(0);
  const [target, setTarget] = useState(initial);
  const lastPanel = useRef(initial);
  const [view, setView] = useState<'split' | 'chat' | 'details'>('split');
  const root = useRef<HTMLElement>(null);
  const openDetails = useRef(!!requested);
  const panelFocus = useRef(false);
  const returnTo = useRef<string | null>(null);
  // The sidebar can change width without a window resize. Retain both drafts
  // and the selected tab when there is only room for one pane at a time.
  useLayoutEffect(() => {
    const workspace = root.current;
    if (!workspace || typeof ResizeObserver === 'undefined') return;
    let compact = false;
    const observer = new ResizeObserver(([entry]) => {
      if (!entry) return;
      const narrow = entry.contentRect.width < 760;
      const explicit = openDetails.current;
      openDetails.current = false;
      if (compact === narrow) return;
      compact = narrow;
      if (compact && workspace.querySelector('aside:focus-within')) {
        toolbar?.querySelector<HTMLButtonElement>('[data-panel-toggle]')?.focus();
      }
      setView(compact ? explicit ? 'details' : 'chat' : 'split');
    });
    observer.observe(workspace);
    return () => observer.disconnect();
  }, [toolbar]);
  function open(next: string) {
    if (browser?.open) browser.close();
    if (next) lastPanel.current = next;
    if (view !== 'split') {
      if (view === 'chat' || !next) panelFocus.current = true;
      setView(next ? 'details' : 'chat');
    }
    if (next || view === 'split') setTarget(next);
  }
  // Only move focus when the action removes its own button. Transcript and
  // composer actions keep their focus, including when they open the same tab.
  function switchPanel(next: string) {
    if (view !== 'chat' && next === target && next !== 'summary') {
      root.current?.querySelector<HTMLButtonElement>('.session-panel [role=tab][aria-selected=true]')?.focus();
      return;
    }
    if (target === 'summary') returnTo.current = document.activeElement?.getAttribute('data-inspect') ?? null;
    panelFocus.current = true;
    open(next);
  }
  useLayoutEffect(() => {
    if (!panelFocus.current || !root.current) return;
    panelFocus.current = false;
    if (!target || view === 'chat') {
      toolbar?.querySelector<HTMLButtonElement>('[data-panel-toggle]')?.focus();
    } else if (target === 'summary') {
      const buttons = root.current.querySelectorAll<HTMLButtonElement>('.session-inspector button');
      const previous = [...buttons].find(button => button.dataset.inspect === returnTo.current);
      (previous ?? buttons[0])?.focus();
    } else {
      root.current.querySelector<HTMLButtonElement>('.session-panel [role=tab][aria-selected=true]')?.focus();
    }
  }, [target, toolbar, view]);
  const live = sequence !== undefined;
  const { tabs } = session;
  const plan = tabs.includes('plan') ? 'plan' : 'check';
  const show = !browser?.open && target !== '' && view !== 'chat';
  const bindings = useBindings();
  const hasTerminal = !live || tabs.includes('term');
  useEffect(() => {
    function shortcut(e: KeyboardEvent) {
      if (!canNavigate(e) || document.querySelector('.sidebar-region[data-drawer]')) return;
      const quick = e.ctrlKey && !e.metaKey;
      const review = quick && e.shiftKey && !e.altKey && e.code === 'KeyG' && sessionTabs(session).includes('diff');
      const toggle = quick && !e.shiftKey && e.altKey && e.code === 'KeyB';
      const terminal = hasTerminal && chordOf(e) === bindings.terminal;
      if (!review && !toggle && !terminal) return;
      e.preventDefault();
      if (toggle) open(show ? '' : lastPanel.current);
      else switchPanel(review ? 'diff' : 'term');
    }
    window.addEventListener('keydown', shortcut);
    return () => window.removeEventListener('keydown', shortcut);
  }, [bindings, hasTerminal, view, target, session, show]);

  return <main ref={root} className="with-aside" data-ready data-summary={show && target === 'summary' && view === 'split' || undefined} data-details-only={show && view === 'details' || undefined}
    onKeyDown={event => {
      if (view !== 'details' || event.key !== 'Escape' || event.defaultPrevented || event.repeat ||
          event.nativeEvent.isComposing || event.keyCode === 229) return;
      event.preventDefault();
      open('');
    }}>
    {toolbar && createPortal(<div className="workspace-tools">
      {hasTerminal && <IconButton icon="terminal" aria-keyshortcuts={bindings.terminal} label={t('panel.term')}
        aria-pressed={show && target === 'term'} onClick={() => open('term')}/>}
      {(!live || tabs.includes(plan)) && <IconButton icon="plan" label={t(`panel.${plan}`)}
        aria-pressed={show && target === plan} onClick={() => open(plan)}/>}
      <ShareChat session={session}/>
      <IconButton data-panel-toggle icon="panel" label={t('session.panel')} aria-pressed={show} onClick={() => open(show ? '' : target || lastPanel.current)}/>
    </div>, toolbar)}
    <h1 className="sr">{session.name}</h1>
    {/* Suspend keyboard handlers for hidden approvals and running tasks. */}
    <Activity mode={show && view === 'details' ? 'hidden' : 'visible'}>
      <Conversation session={session} attach={attach} readOnly={live ? !session.canControl : scene === 'terminal'}
        sequence={sequence} onOpen={open} notice={notice} extra={extra && (item => extra(item, open))}/>
    </Activity>
    <Activity mode={show ? 'visible' : 'hidden'}>
      {target === 'summary' ? <Inspector session={session} readOnly={readOnly} onOpen={switchPanel}
        details={details} toggleDetails={() => setDetails(!details)}
        onAdd={(!live || (session.canControl && session.previewProject)) && scene !== 'terminal' &&
          !session.items.some(item => item.kind === 'question' || item.kind === 'approval') ?
          () => { if (view === 'details') open(''); setAttach(value => value + 1); } : undefined}/> :
        target && <Panel session={session} sequence={sequence} scene={scene} target={target} onOpen={open} onNavigate={switchPanel}
          compact={view === 'details'} onCollapse={() => switchPanel('summary')} onClose={() => switchPanel('')}/>}
    </Activity>
  </main>;
}
