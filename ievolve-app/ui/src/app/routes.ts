import { useSyncExternalStore } from 'react';

export const sections = {
  monitor: [
    ['/monitor', '总览', 'pulse'], ['/monitor/delivery', '交付', 'task'], ['/monitor/compare', '几家对比', 'fork'],
  ],
  manage: [
    ['/manage/memory', '记忆', 'memory'], ['/manage/packs', '能力包', 'pack'],
    ['/manage/executors', '执行器', 'agent'], ['/manage/mcp', 'MCP 服务', 'plug'],
    ['/manage/skills', '技能', 'skill'], ['/manage/access', '授权和外发', 'shield'],
  ],
  settings: [
    ['/settings/general', '常用', 'settings'], ['/settings/model', '模型', 'cpu'],
    ['/settings/project', '这个项目', 'folder'], ['/settings/learning', '学习和记忆', 'memory'],
    ['/settings/appearance', '外观和通知', 'bell'], ['/settings/data', '数据和更新', 'disk'],
  ],
} as const;
export const titles = { monitor: '监控', manage: '管理', settings: '设置', develop: '开发' };
export type Section = keyof typeof titles;
export type Path = '/' | '/setup' | '/dev/states' | `/session/${string}` | (typeof sections)[keyof typeof sections][number][0];
export type Route = { path: Path; section: Section; title: string; id?: string; scene?: string; project?: string };

export function parse(hash: string, dev = import.meta.env.DEV): Route {
  const [path, search] = hash.replace(/^#/, '').split('?');
  const args = new URLSearchParams(search);
  const options = { scene: args.get('scene') ?? undefined, project: args.get('project') ?? undefined };
  for (const section of Object.keys(sections) as Array<keyof typeof sections>) {
    const entry = sections[section].find(([key]) => key === path);
    if (entry) return { path: entry[0], section, title: entry[1], ...options };
  }
  const id = /^\/session\/([\w-]+)$/.exec(path ?? '')?.[1];
  const base = { section: 'develop', ...options } as const;
  if (id) return { ...base, path: `/session/${id}`, id, title: '会话' };
  if (dev && path === '/dev/states') return { ...base, path, title: '界面状态' };
  if (path === '/setup') return { ...base, path, title: '首次启动' };
  return { ...base, path: '/', title: '新会话' };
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
  return parse(useSyncExternalStore(listen, () => location.hash));
}
