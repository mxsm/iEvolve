import { createContext, useContext } from 'react';
import type { UserPreferences } from '../domain/generated';

export const LocalUser = createContext<string | null>(null);
export const Defaults = createContext<Partial<UserPreferences> | undefined>(undefined);
export function useDefaults() {
  return useContext(Defaults);
}

export function sendShortcut(e: { ctrlKey: boolean; metaKey: boolean; altKey: boolean; shiftKey: boolean }, modified = false) {
  return !e.shiftKey && !e.altKey && !e.metaKey && e.ctrlKey === modified;
}
