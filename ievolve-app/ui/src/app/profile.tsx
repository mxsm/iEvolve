import { useMemo } from 'react';
import { useLocalPreference, writePreference } from './localPreference';

export const avatars = { initial: '', tiger: '🐯', panda: '🐼', fox: '🦊', penguin: '🐧' };
export type Avatar = keyof typeof avatars;
export type Profile = { name: string; avatar: Avatar };
const key = 'sidebarProfile';
const defaults: Profile = { name: '', avatar: 'initial' };

function loadProfile(value: string | null): Profile {
  try {
    const saved = JSON.parse(value ?? 'null');
    if (typeof saved?.name === 'string' && saved.name.length <= 32 &&
        typeof saved.avatar === 'string' && Object.hasOwn(avatars, saved.avatar)) {
      return { name: saved.name.trim(), avatar: saved.avatar };
    }
  } catch { /* Older or unreadable preferences use the local user. */ }
  return defaults;
}

export function useProfile() {
  const raw = useLocalPreference(key);
  return useMemo(() => loadProfile(raw), [raw]);
}

export function saveProfile(profile: Profile) {
  return writePreference(key, !profile.name && profile.avatar === 'initial' ? null : JSON.stringify(profile));
}

export function AvatarIcon({ name, avatar }: Profile) {
  const symbol = avatars[avatar] || (/^[a-z]{2}/i.test(name) ? name.slice(0, 2) : Array.from(name)[0])?.toUpperCase();
  return <span className="side-avatar" data-avatar={avatar} data-symbol={symbol} aria-hidden="true"/>;
}
