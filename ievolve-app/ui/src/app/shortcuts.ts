import { useMemo } from 'react';
import { useLocalPreference, writePreference } from './localPreference';

// Only these navigation chords may be rebound. Keep editing, approval and IME keys independent.
export const defaults = {
  newSession: 'Control+N', search: 'Control+K', sidebar: 'Control+B',
  terminal: 'Control+`', settings: 'Control+,',
};
export type Binding = keyof typeof defaults;
export type Bindings = Record<Binding, string>;
export const commands = Object.keys(defaults) as Binding[];
export const allowed = ['B', 'G', 'J', 'K', 'M', 'N', ',', '`'];
const key = 'navigationKeys.v1';

function valid(chord: unknown): chord is string {
  return typeof chord === 'string' && allowed.some(k => chord === 'Control+' + k || chord === 'Control+Shift+' + k);
}

export function decodeBindings(raw: string | null): Bindings {
  if (!raw) return defaults;
  try {
    const data = JSON.parse(raw);
    if (commands.every(action => valid(data?.[action])) && new Set(commands.map(action => data[action])).size === commands.length) {
      return Object.fromEntries(commands.map(action => [action, data[action]])) as Bindings;
    }
  } catch { /* Unreadable bindings leave the defaults accessible. */ }
  return defaults;
}

export function useBindings() {
  const raw = useLocalPreference(key);
  return useMemo(() => decodeBindings(raw), [raw]);
}

export function storeBindings(values: Bindings) {
  if (commands.every(action => values[action] === defaults[action])) return writePreference(key, null);
  const encoded = JSON.stringify(values);
  return decodeBindings(encoded) !== defaults && writePreference(key, encoded);
}

export function chordOf(e: KeyboardEvent) {
  if (e.metaKey || e.altKey || !e.ctrlKey || e.isComposing || e.keyCode === 229 || e.repeat) return;
  const name = e.code === 'Comma' ? ',' : e.code === 'Backquote' ? '`' : e.key.toUpperCase();
  if (allowed.includes(name)) return (e.shiftKey ? 'Control+Shift+' : 'Control+') + name;
}

export function canNavigate(e: KeyboardEvent) {
  return !e.defaultPrevented && !e.repeat && !e.isComposing && e.keyCode !== 229 &&
    !document.querySelector('dialog[open], [aria-modal=true], [role=menu]:not([hidden])');
}
