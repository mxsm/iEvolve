import { useSyncExternalStore } from 'react';

export type Locale = 'zh-CN' | 'en';
export type Language = 'system' | Locale;
const key = 'language';

export function resolveLanguage(choice: Language, system: string): Locale {
  if (choice !== 'system') return choice;
  return /^en(?:-|$)/i.test(system) ? 'en' : 'zh-CN';
}

function read(): Language {
  try {
    const value = localStorage.getItem(key);
    if (value === 'en' || value === 'zh-CN') return value;
  } catch { /* A storage failure must not prevent first paint. */ }
  return 'system';
}

let current = read();
let locale = resolveLanguage(current, typeof window === 'undefined' ? 'zh-CN' : navigator.language);
const subscribers = new Set<() => void>();

function apply(choice: Language) {
  const next = resolveLanguage(choice, typeof window === 'undefined' ? 'zh-CN' : navigator.language);
  if (choice === current && next === locale) return;
  current = choice;
  locale = next;
  for (const notify of subscribers) notify();
}

export function setLanguage(choice: Language) {
  try { localStorage.setItem(key, choice); }
  catch { /* Keep the change for this window if storage is unavailable. */ }
  apply(choice);
}

export function subscribeLanguage(notify: () => void) {
  subscribers.add(notify);
  return () => { subscribers.delete(notify); };
}

export function getLocale() { return locale; }

export function useLanguage() {
  const choice = useSyncExternalStore(subscribeLanguage, () => current);
  return { choice, locale: useSyncExternalStore(subscribeLanguage, getLocale) };
}

function storage(event: StorageEvent) {
  if (event.key === key || event.key === null) apply(read());
}
function systemChanged() { apply(current); }

if (typeof window !== 'undefined') {
  window.addEventListener('storage', storage);
  window.addEventListener('languagechange', systemChanged);
  import.meta.hot?.dispose(() => {
    window.removeEventListener('storage', storage);
    window.removeEventListener('languagechange', systemChanged);
  });
}
