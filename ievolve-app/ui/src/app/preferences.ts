import { useLayoutEffect, useSyncExternalStore } from 'react';

const defaults = { size: 'normal', calm: false, startup: true, modifiedEnter: false, queue: false } as const;
export type Preferences = { size: 'small' | 'normal' | 'large'; calm: boolean; startup: boolean; modifiedEnter: boolean; queue: boolean };
const key = 'appearance';

function subscribe(update: () => void) {
  window.addEventListener(key, update);
  window.addEventListener('storage', update);
  return () => {
    window.removeEventListener(key, update);
    window.removeEventListener('storage', update);
  };
}

export function usePreferences() {
  const stored = useSyncExternalStore(subscribe, () => localStorage.getItem(key));
  let prefs: Preferences = defaults;
  try {
    const value = JSON.parse(stored ?? '{}');
    prefs = {
      size: value.size === 'small' || value.size === 'large' ? value.size : 'normal',
      calm: value.calm === true,
      startup: value.startup !== false,
      modifiedEnter: value.modifiedEnter === true,
      queue: value.queue === true,
    };
  } catch { /* Fall back to defaults for an unreadable preference. */ }
  const { size, calm } = prefs;
  useLayoutEffect(() => {
    const root = document.documentElement;
    root.dataset.size = size;
    root.dataset.calm = String(calm);
  }, [size, calm]);

  function update(change: Partial<Preferences>) {
    localStorage.setItem(key, JSON.stringify({ ...prefs, ...change }));
    window.dispatchEvent(new Event(key));
  }
  return { ...prefs, update };
}
