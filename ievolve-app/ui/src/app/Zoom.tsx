import { useEffect, useLayoutEffect, useState } from 'react';
import { Icon, IconButton } from '../components/ui';
import { useT } from '../i18n';
import { useLocalPreference, writePreference } from './localPreference';
import { canNavigate } from './shortcuts';

const key = 'windowZoom.v1';
const levels = [80, 90, 100, 110, 125, 150, 175, 200];

export function useZoom() {
  const saved = Number(useLocalPreference(key));
  const value = levels.includes(saved) ? saved : 100;
  const index = levels.indexOf(value);
  function change(direction: number) {
    const next = !direction ? 100 : levels[index + direction];
    if (next !== undefined && next !== value) writePreference(key, next === 100 ? null : String(next));
  }
  return {value, change, smaller: index > 0, larger: index < levels.length - 1};
}

export function ZoomControl() {
  const t = useT();
  const { value, change, smaller, larger } = useZoom();
  return <div className="pref-row">
    <Icon name="expand"/><span>{t('nav.zoom')}<small>{t('nav.zoomNote')}</small></span>
    <div className="zoom-control" role="group" aria-label={t('nav.zoom')}>
      <IconButton small icon="min" disabled={!smaller} label={t('nav.zoomOut')} onClick={() => change(-1)}/>
      <button aria-label={t('nav.zoomReset') + ' · ' + value + '%'} title={t('nav.zoomReset')} onClick={() => change(0)}>{value}%</button>
      <IconButton small icon="plus" disabled={!larger} label={t('nav.zoomIn')} onClick={() => change(1)}/>
    </div>
  </div>;
}

export function WindowZoom() {
  const t = useT();
  const {value, change} = useZoom();
  const [notice, show] = useState(false);
  useLayoutEffect(() => {
    const log = document.querySelector<HTMLElement>('.chat-log');
    const follow = log && log.scrollHeight - log.scrollTop - log.clientHeight < 32;
    document.documentElement.style.zoom = value === 100 ? '' : String(value / 100);
    window.dispatchEvent(new Event('resize'));
    if (follow) log.scrollTop = log.scrollHeight;
  }, [value]);
  useLayoutEffect(() => () => { document.documentElement.style.zoom = ''; }, []);
  useEffect(() => {
    function adjust(e: KeyboardEvent) {
      if (!e.ctrlKey || e.metaKey || e.altKey || !canNavigate(e)) return;
      const delta = e.key === '+' || e.key === '=' ? 1 : e.key === '-' ? -1 : e.key === '0' ? 0 : undefined;
      if (delta === undefined) return;
      e.preventDefault();
      change(delta);
      show(true);
    }
    window.addEventListener('keydown', adjust);
    return () => window.removeEventListener('keydown', adjust);
  }, [change]);
  useEffect(() => {
    if (!notice) return;
    const timeout = setTimeout(() => show(false), 1200);
    return () => clearTimeout(timeout);
  }, [notice, value]);
  return notice ? <div className="zoom-note" role="status">{t('nav.zoom')} {value}%</div> : null;
}
