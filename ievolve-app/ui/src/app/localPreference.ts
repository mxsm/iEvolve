import { useCallback, useSyncExternalStore } from 'react';

// The storage event is delivered to other windows. Notify the current window separately.
export function useLocalPreference(key: string) {
  const subscribe = useCallback((update: () => void) => {
    window.addEventListener(key, update);
    window.addEventListener('storage', update);
    return () => {
      window.removeEventListener(key, update);
      window.removeEventListener('storage', update);
    };
  }, [key]);
  return useSyncExternalStore(subscribe, () => {
    try { return localStorage.getItem(key); }
    catch { return null; }
  });
}

export function writePreference(key: string, value: string | null) {
  try {
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, value);
    window.dispatchEvent(new Event(key));
    return true;
  } catch { return false; }
}
