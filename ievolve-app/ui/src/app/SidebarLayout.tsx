import { useCallback, useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from 'react';
import { useT } from '../i18n';
import { isKnowledge, type Route } from './routes';

const minimum = 216;
const scale = () => Number(document.documentElement.style.zoom) || 1;
const viewport = () => innerWidth / scale();
const standard = () => Math.max(240, Math.min(416, Math.round(viewport() * .1605)));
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
  return Math.max(minimum, Math.min(Math.max(maximum, Math.ceil(standard() / step) * step), Math.floor((viewport() - 240) / step) * step));
}

export function useSidebar(route: Route) {
  const narrow = useSyncExternalStore(subscribe, () => viewport() < maximum + 480);
  // Leave room for the model and effort controls in both composers.
  const compact = useSyncExternalStore(subscribe, () => viewport() < maximum + 380);
  const settings = route.section === 'settings' || (route.section === 'manage' && !isKnowledge(route.path));
  const drawer = settings || narrow && (route.section !== 'develop' || route.path === '/history') || compact;
  const [hidden, hide] = useState(false);
  const [opened, open] = useState(false);
  useEffect(() => open(false), [route.path, route.project, drawer]);
  const collapse = useCallback((value: boolean) => drawer ? open(!value) : hide(value), [drawer]);
  return { drawer, collapsed: drawer ? !opened : hidden, collapse };
}

function savedWidth() {
  try {
    const value = Number(localStorage.getItem(key));
    if (value >= minimum && value <= 416 && value % (step / 2) === 0) return value;
  } catch { /* The default also works when local storage is disabled. */ }
  return undefined;
}

type Props = { drawer: boolean; close: () => void; children: ReactNode };

export function SidebarLayout({ drawer, close, children }: Props) {
  const t = useT();
  const nav = useRef<HTMLElement>(null);
  const [preferred, setPreferred] = useState(savedWidth);
  const max = useSyncExternalStore(subscribe, limit);
  const defaultWidth = useSyncExternalStore(subscribe, standard);
  const [drag, setDrag] = useState<{ start: number; initial: number; width: number }>();
  const width = Math.min(drag?.width ?? preferred ?? defaultWidth, drawer ? maximum : max);
  function snapDrag(value: number) {
    return Math.max(minimum, Math.min(max, Math.round(value / step) * step));
  }
  function save(value?: number) {
    setPreferred(value);
    try {
      if (value === undefined) localStorage.removeItem(key);
      else localStorage.setItem(key, String(value));
    } catch { /* The current window retains the chosen width. */ }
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
        else if (drawer) close();
      }}>
      <div id="sidebar" className="sidebar" style={{ width }}>{children}</div>
      {!drawer && <div className="sidebar-divider" role="separator" aria-orientation="vertical"
        aria-label={t('nav.resize')} title={t('nav.resizeHint')} aria-controls="sidebar" tabIndex={0}
        aria-valuemin={minimum} aria-valuemax={max} aria-valuenow={width}
        data-dragging={!!drag || undefined} onDoubleClick={() => save()}
        onKeyDown={event => {
          if (event.altKey || event.ctrlKey || event.metaKey || event.nativeEvent.isComposing) return;
          if (event.key === 'Enter') {
            event.preventDefault();
            event.stopPropagation();
            save();
            return;
          }
          const next: Record<string, number> = { ArrowLeft: snapDrag(width - step), ArrowRight: snapDrag(width + step), Home: minimum, End: max };
          const requested = next[event.key];
          if (requested === undefined) return;
          event.preventDefault();
          const value = Math.max(minimum, Math.min(max, requested));
          if (value !== width) save(value);
        }}
        onPointerDown={event => {
          if (!event.isPrimary || event.button !== 0) return;
          event.currentTarget.setPointerCapture(event.pointerId);
          setDrag({ start: event.clientX, initial: width, width });
        }}
        onPointerMove={event => {
          if (!drag || !event.isPrimary) return;
          const next = snapDrag(drag.initial + (event.clientX - drag.start) / scale());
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
