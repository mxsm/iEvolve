import { useSyncExternalStore } from 'react';

export type Locale = 'zh-CN' | 'en';
export type Language = 'system' | Locale;
const key = 'language';

/**
 * Picks the interface language. An explicit choice always wins.
 *
 * In `system` mode, `en` and tags that start with `en-` select English, regardless of case.
 * Every other tag falls back to `zh-CN`: `en-GB` gives `en` and `fr-FR` gives `zh-CN`.
 */
export function resolveLanguage(choice: Language, system: string): Locale {
  if (choice !== 'system') return choice;
  return /^en(?:-|$)/i.test(system) ? 'en' : 'zh-CN';
}

function read(fallback: Language = 'system'): Language {
  try {
    const value = localStorage.getItem(key);
    if (value === 'en' || value === 'zh-CN') return value;
  } catch { return fallback; }
  return 'system';
}

let current = read();
let temporary = false;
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
  try { localStorage.setItem(key, choice); temporary = false; }
  catch { temporary = true; }
  apply(choice);
}

/** A suspended webview can miss storage and system locale notifications. */
export function refreshLanguage() {
  apply(temporary ? current : read(current));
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
  if (event.key === key || event.key === null) refreshLanguage();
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
