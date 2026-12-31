import { storedValue } from './display';
import { useEffect, useSyncExternalStore } from 'react';

export const themes = [
  { key: 'system', name: 'nav.system' },
  { key: 'dark', name: 'nav.dark' },
  { key: 'light', name: 'nav.light' },
] as const;
export type Theme = typeof themes[number]['key'];

function read(): Theme {
  const saved = storedValue('theme');
  return saved === 'dark' || saved === 'light' ? saved : 'system';
}

export function setTheme(theme: Theme) {
  try { localStorage.setItem('theme', theme); }
  catch { return; }
  window.dispatchEvent(new Event('theme'));
}

function subscribe(update: () => void) {
  window.addEventListener('theme', update);
  window.addEventListener('storage', update);
  document.addEventListener('visibilitychange', update);
  return () => {
    document.removeEventListener('visibilitychange', update);
    window.removeEventListener('theme', update);
    window.removeEventListener('storage', update);
  };
}

export function useTheme(override?: Theme) {
  const stored = useSyncExternalStore(subscribe, read);
  const theme = override ?? stored;
  // Approval and tray windows cannot load general preferences. Share only the display choice.
  useEffect(() => {
    if (override && override !== stored) setTheme(override);
  }, [override, stored]);
  useEffect(() => {
    const media = window.matchMedia('(prefers-color-scheme: dark)');
    const apply = () => {
      document.documentElement.dataset.theme = theme === 'system' ? (media.matches ? 'dark' : 'light') : theme;
    };
    apply();
    media.addEventListener('change', apply);
    return () => media.removeEventListener('change', apply);
  }, [theme]);
  return theme;
}
