import { useEffect, useMemo, useRef } from 'react';
import { useLocalPreference, writePreference } from './localPreference';

export const avatars = { initial: '', tiger: '🐯', panda: '🐼', fox: '🦊', penguin: '🐧' };
export type Avatar = keyof typeof avatars;
export type Profile = { name: string; avatar: Avatar; username?: string; photo?: string };
const key = 'sidebarProfile';
const defaults: Profile = { name: '', avatar: 'initial' };

function loadProfile(value: string | null): Profile {
  try {
    const saved = JSON.parse(value ?? 'null');
    if (typeof saved?.name === 'string' && saved.name.length <= 32 &&
        typeof saved.avatar === 'string' && Object.hasOwn(avatars, saved.avatar)) {
      const username = typeof saved.username === 'string' && saved.username.length <= 32 ? saved.username : undefined;
      const photo = typeof saved.photo === 'string' && saved.photo.length <= 131072 && /^[A-Za-z0-9+/]+=*$/.test(saved.photo) ? saved.photo : undefined;
      return { name: saved.name.trim(), avatar: saved.avatar, username, photo };
    }
  } catch { /* Older or unreadable preferences use the local user. */ }
  return defaults;
}

export function useProfile() {
  const raw = useLocalPreference(key);
  return useMemo(() => loadProfile(raw), [raw]);
}

export function saveProfile(profile: Profile) {
  return writePreference(key, !profile.name && !profile.photo && !profile.username && profile.avatar === 'initial' ? null : JSON.stringify(profile));
}

export async function readPhoto(file: File) {
  if (file.size > 5 * 1024 * 1024 || !['image/jpeg','image/png','image/webp'].includes(file.type)) throw new Error('Invalid picture');
  const bitmap = await createImageBitmap(file);
  const canvas = document.createElement('canvas');
  canvas.width = canvas.height = 128;
  const size = Math.min(bitmap.width,bitmap.height);
  const ctx = canvas.getContext('2d')!;
  ctx.drawImage(bitmap,(bitmap.width-size)/2,(bitmap.height-size)/2,size,size,0,0,128,128);
  bitmap.close();
  // Store only the resized pixels. No filename, original bytes, or metadata.
  const pixels = ctx.getImageData(0,0,128,128).data;
  return btoa(Array.from(pixels, byte => String.fromCharCode(byte)).join(''));
}

export function AvatarIcon({ name, avatar, photo }: Profile) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    if (!photo || !canvas.current) return;
    try {
      const pixels = Uint8ClampedArray.from(atob(photo), c => c.charCodeAt(0));
      canvas.current.getContext('2d')?.putImageData(new ImageData(pixels,128,128),0,0);
    } catch { /* An invalid local preference must not stop the app. */ }
  }, [photo]);
  const symbol = avatars[avatar] || (/^[a-z]{2}/i.test(name) ? name.slice(0, 2) : Array.from(name)[0])?.toUpperCase();
  if (photo) return <span className="side-avatar" aria-hidden="true">
    <canvas ref={canvas} width={128} height={128}/>
  </span>;
  return <span className="side-avatar" data-avatar={avatar} data-symbol={symbol} aria-hidden="true"/>;
}
