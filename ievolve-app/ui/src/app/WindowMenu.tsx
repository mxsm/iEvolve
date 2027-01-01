import { useEffect, useRef, useState } from 'react';
import { IconButton, Menu } from '../components/ui';
import { useT } from '../i18n';
import { href } from './routes';
import type { PickerMode } from './Sidebar';
import { canNavigate, useBindings } from './shortcuts';
import { useZoom } from './Zoom';

type Props = {
  project?: string;
  setup: boolean;
  collapsed: boolean;
  collapse: (value: boolean) => void;
  openPicker: (mode: PickerMode) => void;
};

export function WindowMenu({ project, setup, collapsed, collapse, openPicker }: Props) {
  const t = useT();
  const keys = useBindings();
  const zoom = useZoom();
  const options = project ? {project} : undefined;
  const [trail, setTrail] = useState(() => ({ list: [location.hash], index: 0 }));
  const editor = useRef<HTMLInputElement | HTMLTextAreaElement | null>(null);
  useEffect(() => {
    function visited() {
      const hash = location.hash;
      setTrail(old => {
        if (hash === old.list[old.index]) return old;
        const list = [...old.list.slice(0, old.index + 1), hash].slice(-100);
        return {list, index: list.length - 1};
      });
    }
    function remember(event: FocusEvent) {
      const el = event.target;
      if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) editor.current = el;
    }
    window.addEventListener('hashchange', visited);
    document.addEventListener('focusin', remember);
    return () => {
      window.removeEventListener('hashchange', visited);
      document.removeEventListener('focusin', remember);
    };
  }, []);
  function go(step: number) {
    const index = trail.index + step;
    const next = trail.list[index];
    if (next === undefined) return;
    setTrail({list: trail.list, index});
    location.hash = next;
  }
  useEffect(() => {
    function navigate(e: KeyboardEvent) {
      if (!canNavigate(e) || !e.ctrlKey || e.altKey || e.shiftKey || e.metaKey) return;
      if (!['[',']','/','o','O'].includes(e.key)) return;
      e.preventDefault();
      if (e.key === '[' || e.key === ']') go(e.key === '[' ? -1 : 1);
      else if (e.key === '/') location.hash = href('/settings/shortcuts',options);
      else openPicker('projects');
    }
    window.addEventListener('keydown', navigate);
    return () => window.removeEventListener('keydown', navigate);
  }, [trail,project,openPicker]);
  const sidebarLabel = t(collapsed ? 'nav.expand' : 'nav.collapse');
  return <div className="window-menu">
    <IconButton icon="side" size={16} data-expand-sidebar={collapsed || undefined} label={sidebarLabel}
      aria-keyshortcuts={keys.sidebar} onClick={() => collapse(!collapsed)}/>
    <IconButton icon="back" size={16} label={t('nav.backward')} disabled={!trail.index} onClick={() => go(-1)}/>
    <IconButton icon="right" size={16} label={t('nav.forward')} disabled={trail.index === trail.list.length - 1} onClick={() => go(1)}/>
    <Menu className="menu-label" placement="down" label={t('nav.fileMenu')} trigger={t('nav.fileMenu')}>
      {close => <>
        <a role="menuitem" href={setup ? href('/setup') : href('/',options)} onClick={close}>{t('nav.newChat')}</a>
        <button role="menuitem" onClick={() => { close(); openPicker('projects'); }}>{t('nav.projectDialog')}</button>
        <a role="menuitem" href={href('/history',options)} onClick={close}>{t('nav.allSessions')}</a>
        <div role="separator"/>
        <a role="menuitem" href={href('/settings/general',options)} onClick={close}>{t('nav.settings')}</a>
      </>}
    </Menu>
    <Menu className="menu-label" placement="down" label={t('nav.menuEdit')} trigger={t('nav.editMenu')}>
      {close => <>
        {(['undo','redo','copy','selectAll'] as const).map(command =>
          <button role="menuitem" key={command} onClick={() => {
            close();
            if (!window.getSelection()?.toString()) editor.current?.focus();
            document.execCommand(command);
          }}>{t(`nav.${command}`)}</button>)}
        <div role="separator"/>
        <button role="menuitem" onClick={() => { close(); openPicker('search'); }}>{t('nav.search')}</button>
      </>}
    </Menu>
    <Menu className="menu-label" placement="down" label={t('nav.viewMenu')} trigger={t('nav.viewMenu')}>
      {close => <>
        <button role="menuitem" disabled={!zoom.larger} onClick={() => { zoom.change(1); close(); }}><span className="grow">{t('nav.zoomIn')}</span><kbd>Ctrl +</kbd></button>
        <button role="menuitem" disabled={!zoom.smaller} onClick={() => { zoom.change(-1); close(); }}><span className="grow">{t('nav.zoomOut')}</span><kbd>Ctrl −</kbd></button>
        <button role="menuitem" onClick={() => { zoom.change(0); close(); }}><span className="grow">{t('nav.zoomReset')}</span>{zoom.value}%</button>
        <div role="separator"/>
        <button role="menuitem" onClick={() => { close(); collapse(!collapsed); }}>{sidebarLabel}</button>
        <a role="menuitem" href={href('/monitor',options)} onClick={close}>{t('nav.taskMonitor')}</a>
        <a role="menuitem" href={href('/manage/memory',options)} onClick={close}>{t('nav.projectMemory')}</a>
        <a role="menuitem" href={href('/manage/executors',options)} onClick={close}>{t('nav.tools')}</a>
      </>}
    </Menu>
    <Menu className="menu-label" placement="down" label={t('nav.helpMenu')} trigger={t('nav.helpMenu')}>
      {close => <>
        <a role="menuitem" href={href('/settings/shortcuts',options)} onClick={close}>{t('nav.profile.shortcuts')}</a>
        <a role="menuitem" href={href('/settings/data',options)} onClick={close}>{t('nav.data')}</a>
      </>}
    </Menu>
  </div>;
}
