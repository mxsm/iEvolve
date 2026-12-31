import { useLayoutEffect, useSyncExternalStore } from 'react';
import { appearanceKey as key, type Preferences, readPreferences, storedValue } from './display';

export type { Preferences } from './display';

function subscribe(update: () => void) {
  window.addEventListener(key, update);
  window.addEventListener('storage', update);
  document.addEventListener('visibilitychange', update);
  return () => {
    window.removeEventListener(key, update);
    window.removeEventListener('storage', update);
    document.removeEventListener('visibilitychange', update);
  };
}

function read() { return storedValue(key); }

function update(change: Partial<Preferences>) {
  try { localStorage.setItem(key, JSON.stringify({ ...readPreferences(read()), ...change })); }
  catch { return false; }
  window.dispatchEvent(new Event(key));
  return true;
}

export function useStartupAnimation() {
  const { startup } = readPreferences(useSyncExternalStore(subscribe, read));
  return { startup, change: (startup: boolean) => update({ startup }) };
}

export function usePreferences(profile?: { size: number; reduceMotion: boolean }) {
  const prefs = readPreferences(useSyncExternalStore(subscribe, read));
  const size = !profile ? prefs.size : profile.size === 90 ? 'small' : profile.size === 110 ? 'large' :
    profile.size === 125 ? 'extra' : 'normal';
  const calm = profile ? !!profile.reduceMotion : prefs.calm;
  useLayoutEffect(() => {
    const root = document.documentElement;
    root.dataset.size = size;
    root.dataset.calm = String(calm);
    if (prefs.size !== size || prefs.calm !== calm) update({ size, calm });
  }, [size, calm, prefs.size, prefs.calm]);

  return { ...prefs, size, calm, update };
}
