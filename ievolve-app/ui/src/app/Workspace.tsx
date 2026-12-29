import { useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import type { SessionView } from '../backend/contract';
import { Icon, IconButton, Menu } from '../components/ui';
import type { SessionItem } from '../domain/types';
import { useT } from '../i18n';
import { Inspector } from '../pages/panel/Inspector';
import { Panel } from '../pages/panel/Panel';
import { Conversation } from '../pages/session/Conversation';
import { href } from './routes';

export function WorkspaceTitle({ heading, readOnly, live }: { heading: string; readOnly?: boolean; live?: boolean }) {
  const t = useT();
  return <div className="workspace-title" data-tauri-drag-region>
    <span className="clip" data-tauri-drag-region aria-current="page" title={heading}>{heading}</span>
    <Menu label={t('nav.workspaceActions')} trigger={<Icon name="more" size={17} width={3}/>} className="icon-btn s" placement="down">
      {close => <>
        <a role="menuitem" href={href('/setup')} onClick={close}>
          <Icon name="shieldok" size={16}/>{live ? t('common.startupChecks') : t('nav.sandbox')}
          {!live && <span className={readOnly ? 'c-sun' : 'c-ok'}>{t(readOnly ? 'nav.viewOnly' : 'nav.enabled')}</span>}
        </a>
        <a role="menuitem" href={href('/settings/general')} onClick={close}><Icon name="gear" size={16}/>{t('nav.settings')}</a>
      </>}
    </Menu>
  </div>;
}

type Props = {
  session: SessionView;
  toolbar: HTMLElement | null;
  sequence?: number;
  scene?: string;
  readOnly?: boolean;
  notice?: ReactNode;
  extra?: (item: SessionItem, open: (tab: string) => void) => ReactNode;
};

export function Workspace({ session, toolbar, sequence, scene, readOnly, notice, extra }: Props) {
  const t = useT();
  // A preview or a focused diff should open directly in its detail view.
  const initial = session.preview ? 'preview' : scene === 'large' || scene === 'unsafe' ? 'diff' : 'summary';
  const [target, open] = useState(initial);
  const root = useRef<HTMLElement>(null);
  const panelFocus = useRef(false);
  const returnTo = useRef<string | null>(null);
  // Only move focus when the action removes its own button. Transcript and
  // composer actions keep their focus, including when they open the same tab.
  function switchPanel(next: string) {
    if (target === 'summary') returnTo.current = document.activeElement?.getAttribute('data-inspect') ?? null;
    panelFocus.current = true;
    open(next);
  }
  useLayoutEffect(() => {
    if (!panelFocus.current || !root.current) return;
    panelFocus.current = false;
    if (target === 'summary') {
      const buttons = root.current.querySelectorAll<HTMLButtonElement>('.session-inspector button');
      const previous = [...buttons].find(button => button.dataset.inspect === returnTo.current);
      (previous ?? buttons[0])?.focus();
    } else if (target) {
      root.current.querySelector<HTMLButtonElement>('.session-panel [role=tab][aria-selected=true]')?.focus();
    } else {
      toolbar?.querySelector<HTMLButtonElement>('[data-panel-toggle]')?.focus();
    }
  }, [target, toolbar]);
  const live = sequence !== undefined;
  const { tabs } = session;
  const plan = tabs.includes('plan') ? 'plan' : 'check';
  const show = target !== '';
  return <main ref={root} className="with-aside" data-ready>
    {toolbar && createPortal(<div className="workspace-tools">
      {(!live || tabs.includes('term')) && <IconButton icon="terminal" label={t('panel.term')}
        aria-pressed={target === 'term'} onClick={() => open('term')}/>}
      {(!live || tabs.includes(plan)) && <IconButton icon="plan" label={t(`panel.${plan}`)}
        aria-pressed={target === plan} onClick={() => open(plan)}/>}
      <IconButton data-panel-toggle icon="panel" label={t('session.panel')} aria-pressed={show} onClick={() => open(show ? '' : 'summary')}/>
    </div>, toolbar)}
    <h1 className="sr">{session.name}</h1>
    <Conversation session={session} readOnly={live ? !session.canControl : scene === 'terminal'}
      sequence={sequence} onOpen={open} notice={notice} extra={extra && (item => extra(item, open))}/>
    {target === 'summary' ? <Inspector session={session} readOnly={readOnly} onOpen={switchPanel}/> :
      show && <Panel session={session} sequence={sequence} scene={scene} target={target} onOpen={open}
        onCollapse={() => switchPanel('summary')} onClose={() => switchPanel('')}/>}
  </main>;
}
