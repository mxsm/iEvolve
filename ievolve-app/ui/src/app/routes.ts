import { useMemo, useSyncExternalStore } from 'react';
import { tr, useT } from '../i18n';

export const sections = {
  monitor: [
    ['/monitor', 'nav.overview', 'pulse'], ['/monitor/subtasks', 'nav.subtasks', 'stack'],
    ['/monitor/delivery', 'nav.delivery', 'task'], ['/monitor/compare', 'nav.compare', 'fork'],
  ],
  manage: [
    ['/manage/memory', 'nav.memory', 'memory'], ['/manage/suggestions', 'nav.suggestions', 'clock'],
    ['/manage/packs', 'nav.packs', 'pack'],
    ['/manage/executors', 'nav.executors', 'agent'], ['/manage/mcp', 'nav.mcp', 'plug'],
    ['/manage/skills', 'nav.skills', 'skill'], ['/manage/access', 'nav.access', 'shield'],
  ],
  settings: [
    ['/settings/general', 'nav.general', 'settings'], ['/settings/profile', 'nav.profile.edit', 'user'],
    ['/settings/model', 'nav.model', 'cpu'],
    ['/settings/project', 'nav.projectSettings', 'folder'], ['/settings/learning', 'nav.learning', 'memory'],
    ['/settings/appearance', 'nav.appearance', 'palette'], ['/settings/shortcuts', 'nav.profile.shortcuts', 'keyboard'],
    ['/settings/data', 'nav.data', 'disk'],
  ],
} as const;
export const knowledgePages = sections.manage.slice(0, 3);
export const toolPages = sections.manage.slice(3);
export const isKnowledge = (path: string) => knowledgePages.some(([url]) => url === path);
export const titles = { monitor: 'nav.monitor', manage: 'nav.manage', settings: 'nav.settings', develop: 'nav.develop' } as const;
export type Section = keyof typeof titles;
export const destinations = {
  '/spaces': 'nav.spaces', '/reviews': 'nav.reviewHub', '/plugins': 'nav.plugins',
} as const;
export type Destination = keyof typeof destinations;
export function isDestination(path: string): path is Destination {
  return Object.hasOwn(destinations, path);
}
export type Path = '/' | '/history' | '/setup' | '/dev/states' | Destination | `/session/${string}` | (typeof sections)[keyof typeof sections][number][0];
export type AccessSource = 'draft' | 'defaults' | 'advanced' | 'project' | 'permissions';
export type Route = { path: Path; source?:AccessSource; section: Section; title: string; id?: string; scene?: string; project?: string };

export function parse(hash: string, dev = import.meta.env.DEV, t = tr): Route {
  const [path, search] = hash.replace(/^#/, '').split('?');
  const args = new URLSearchParams(search);
  const options = { scene: args.get('scene') ?? undefined, project: args.get('project') ?? undefined };
  for (const section of Object.keys(sections) as Array<keyof typeof sections>) {
    const entry = sections[section].find(([key]) => key === path);
    if (entry) return { path: entry[0], section, title: t(entry[1]), ...options };
  }
  const id = /^\/session\/([\w-]+)$/.exec(path ?? '')?.[1];
  const base = { section: 'develop', ...options } as const;
  if (path && isDestination(path)) return { ...base, path, title: t(destinations[path]) };
  if (path === '/history') return { ...base, path, title: t('nav.allSessions') };
  if (id) return { ...base, path: `/session/${id}`, id, title: t('nav.session') };
  if (dev && path === '/dev/states') return { ...base, path, title: t('common.states') };
  if (path === '/setup') {
    const source = args.get('source');
    return { ...base, path, title: t('common.firstRun'),
      ...(options.scene === 'access' && (source === 'draft' || source === 'defaults' || source === 'advanced' || source === 'project' || source === 'permissions')
        ? {source} : {}) };
  }
  return { ...base, path: '/', title: t('nav.newSession') };
}

export function href(path: Path, options: Record<string, string> = {}) {
  const query = new URLSearchParams(options).toString();
  return '#' + path + (query ? '?' + query : '');
}

function listen(change: () => void) {
  window.addEventListener('hashchange', change);
  return () => window.removeEventListener('hashchange', change);
}

export function useRoute() {
  const t = useT();
  const hash = useSyncExternalStore(listen, () => location.hash);
  return useMemo(() => parse(hash, import.meta.env.DEV, t), [hash, t]);
}
