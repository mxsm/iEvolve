import { useCallback, useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from 'react';
import { useT } from '../i18n';
import type { Route } from './routes';

const minimum = 216;
const standard = 240;
const maximum = 384;
const step = 8;
const key = 'sidebarWidth';

function subscribe(update: () => void) {
  window.addEventListener('resize', update);
  return () => window.removeEventListener('resize', update);
}

// The conversation needs at least 240 logical pixels. More complex pages
// use a drawer when a full sidebar could leave them less than 480.
function limit() {
  return Math.max(minimum, Math.min(maximum, Math.floor((innerWidth - 240) / step) * step));
}

export function useSidebar(route: Route) {
  const narrow = useSyncExternalStore(subscribe, () => innerWidth < maximum + 480);
  // Give the home composer enough room for the combined model and effort menu.
  const compactHome = useSyncExternalStore(subscribe, () => innerWidth < maximum + 380);
  const drawer = narrow && route.section !== 'develop' || compactHome && route.path === '/';
  const [hidden, hide] = useState(false);
  const [opened, open] = useState(false);
  useEffect(() => open(false), [route.path, drawer]);
  const collapse = useCallback((value: boolean) => drawer ? open(!value) : hide(value), [drawer]);
  return { drawer, collapsed: drawer ? !opened : hidden, collapse };
}

function savedWidth() {
  const value = Number(localStorage.getItem(key));
  return value >= minimum && value <= maximum && value % step === 0 ? value : standard;
}

type Props = { drawer: boolean; close: () => void; dismissSearch?: () => void; children: ReactNode };

export function SidebarLayout({ drawer, close, dismissSearch, children }: Props) {
  const t = useT();
  const nav = useRef<HTMLElement>(null);
  const [preferred, setPreferred] = useState(savedWidth);
  const max = useSyncExternalStore(subscribe, limit);
  const [drag, setDrag] = useState<{ start: number; initial: number; width: number }>();
  const width = drawer ? preferred : Math.min(drag?.width ?? preferred, max);
  function clamp(value: number) {
    return Math.max(minimum, Math.min(max, Math.round(value / step) * step));
  }
  function save(value: number) {
    setPreferred(value);
    localStorage.setItem(key, String(value));
  }
  useEffect(() => {
    if (!drawer) return;
    if (!nav.current?.contains(document.activeElement)) nav.current?.querySelector('button')?.focus();
    return () => document.querySelector<HTMLButtonElement>('[data-expand-sidebar]')?.focus();
  }, [drawer]);

  return <>
    {drawer && <div className="sidebar-shade" aria-hidden="true" onClick={close}/>}
    <nav className="sidebar-region" ref={nav} data-drawer={drawer || undefined}
      aria-label={t('nav.sidebar')} onClick={event => {
        if (drawer && event.target instanceof Element && event.target.closest('a[href]')) close();
      }} onKeyDown={event => {
        if (event.key !== 'Escape' || event.nativeEvent.isComposing || event.defaultPrevented) return;
        // Dismissing navigation must never reject an approval or interrupt work.
        event.preventDefault();
        event.stopPropagation();
        if (drag) setDrag(undefined);
        else if (dismissSearch) dismissSearch();
        else if (drawer) close();
      }}>
      <div id="sidebar" className="sidebar" style={{ width }}>{children}</div>
      {!drawer && <div className="sidebar-divider" role="separator" aria-orientation="vertical"
        aria-label={t('nav.resize')} title={t('nav.resizeHint')} aria-controls="sidebar" tabIndex={0}
        aria-valuemin={minimum} aria-valuemax={max} aria-valuenow={width}
        data-dragging={!!drag || undefined} onDoubleClick={() => save(standard)}
        onKeyDown={event => {
          if (event.key === 'Enter') event.stopPropagation();
          if (event.altKey || event.ctrlKey || event.metaKey) return;
          const next: Record<string, number> = { ArrowLeft: width - step, ArrowRight: width + step, Home: minimum, End: max, Enter: standard };
          const requested = next[event.key];
          if (requested === undefined) return;
          event.preventDefault();
          const value = clamp(requested);
          if (value !== width || event.key === 'Enter') save(value);
        }}
        onPointerDown={event => {
          if (!event.isPrimary || event.button !== 0) return;
          event.currentTarget.setPointerCapture(event.pointerId);
          setDrag({ start: event.clientX, initial: width, width });
        }}
        onPointerMove={event => {
          if (!drag || !event.isPrimary) return;
          const next = clamp(drag.initial + event.clientX - drag.start);
          if (drag.width !== next) setDrag({ ...drag, width: next });
        }}
        onPointerUp={event => {
          if (!drag || !event.isPrimary) return;
          if (width !== drag.initial) save(width);
          setDrag(undefined);
        }}
        onLostPointerCapture={() => setDrag(undefined)}/>}
    </nav>
  </>;
}
