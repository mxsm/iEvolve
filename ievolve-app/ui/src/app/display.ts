// Only cosmetic device settings are shared with the small windows.
// Keep this reader independent of React so the splash can use it before mount.
export type Display = { size: 'small' | 'normal' | 'large' | 'extra'; calm: boolean; startup: boolean };
export const appearanceKey = 'appearance';

export function storedValue(key: string) {
  try { return localStorage.getItem(key); }
  catch { return null; }
}

export type Preferences = Display & { modifiedEnter: boolean; queue: boolean };

export function readPreferences(raw = storedValue(appearanceKey)): Preferences {
  let value: Partial<Preferences> | null = null;
  try { value = JSON.parse(raw ?? '{}'); }
  catch { /* Ignore malformed data from an earlier launch. */ }
  const size = value?.size;
  return {
    size: size === 'small' || size === 'large' || size === 'extra' ? size : 'normal',
    calm: value?.calm === true,
    startup: value?.startup !== false,
    modifiedEnter: value?.modifiedEnter === true,
    queue: value?.queue === true,
  };
}
