import { Activity, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import type { SessionView } from '../backend/contract';
import { IconButton } from '../components/ui';
import type { SessionItem } from '../domain/types';
import { useT } from '../i18n';
import { canNavigate, chordOf, useBindings } from './shortcuts';
import { Inspector } from '../pages/panel/Inspector';
import { Panel } from '../pages/panel/Panel';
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

export function Workspace({ session, toolbar, sequence, scene, initialPanel, readOnly, notice, extra }: Props) {
  const t = useT();
  // A preview or a focused diff should open directly in its detail view.
  const requested = initialPanel && session.tabs.includes(initialPanel === 'review' ? 'diff' : 'check') ? initialPanel : undefined;
  const initial = requested ? requested : session.preview ? 'preview' : scene === 'large' || scene === 'unsafe' ? 'diff'
    : session.files.length && (session.canControl === undefined || session.tabs.includes('diff')) ? 'review' : 'summary';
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
  const show = target !== '' && view !== 'chat';
  const bindings = useBindings();
  const hasTerminal = !live || tabs.includes('term');
  useEffect(() => {
    if (!hasTerminal) return;
    function shortcut(e: KeyboardEvent) {
      if (!canNavigate(e) || chordOf(e) !== bindings.terminal || document.querySelector('.sidebar-region[data-drawer]')) return;
      e.preventDefault();
      switchPanel('term');
    }
    window.addEventListener('keydown', shortcut);
    return () => window.removeEventListener('keydown', shortcut);
  }, [bindings, hasTerminal, view, target]);

  return <main ref={root} className="with-aside" data-ready data-details-only={view === 'details' || undefined}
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
      <IconButton data-panel-toggle icon="panel" label={t('session.panel')} aria-pressed={show} onClick={() => open(show ? '' : target || lastPanel.current)}/>
    </div>, toolbar)}
    <h1 className="sr">{session.name}</h1>
    {/* Suspend keyboard handlers for hidden approvals and running tasks. */}
    <Activity mode={view === 'details' ? 'hidden' : 'visible'}>
      <Conversation session={session} readOnly={live ? !session.canControl : scene === 'terminal'}
        sequence={sequence} onOpen={open} notice={notice} extra={extra && (item => extra(item, open))}/>
    </Activity>
    <Activity mode={view === 'chat' ? 'hidden' : 'visible'}>
      {target === 'summary' ? <Inspector session={session} readOnly={readOnly} onOpen={switchPanel}/> :
        target && <Panel session={session} sequence={sequence} scene={scene} target={target} onOpen={open} onNavigate={switchPanel}
          compact={view === 'details'} onCollapse={() => switchPanel('summary')} onClose={() => switchPanel('')}/>}
    </Activity>
  </main>;
}
