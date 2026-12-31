import { useLayoutEffect, useRef, type KeyboardEvent } from 'react';
import { Icon } from '../components/ui';
import type { Project } from '../domain/types';
import { useT } from '../i18n';
import { href, isKnowledge, knowledgePages, sections, toolPages, type Route } from './routes';
import '../pages/settings/navigation.css';

function moveFocus(event: KeyboardEvent<HTMLElement>) {
  if (event.altKey || event.ctrlKey || event.shiftKey || event.metaKey || event.nativeEvent.isComposing) return;
  const links = [...event.currentTarget.querySelectorAll('a')];
  const at = links.indexOf(event.target as HTMLAnchorElement);
  if (at < 0) return;
  const keys: Record<string, number> = {
    ArrowUp: at - 1, ArrowLeft: at - 1, ArrowDown: at + 1, ArrowRight: at + 1, Home: 0, End: links.length - 1,
  };
  const next = keys[event.key];
  if (next === undefined) return;
  event.preventDefault();
  links[(next + links.length) % links.length]?.focus();
}

export function SectionNav({ route, project, previous, pending }: { route: Route; project?: Project; previous?: string; pending?: number }) {
  const t = useT();
  const nav = useRef<HTMLElement>(null);
  const { section, path } = route;
  useLayoutEffect(() => {
    nav.current?.querySelector('[aria-current]')?.scrollIntoView?.({ block: 'nearest', inline: 'center' });
  }, [path]);
  const options: Record<string, string> = project?.id ? { project: project.id } : route.project ? { project: route.project } : {};
  const current = project?.sessions.find(s => s.id === previous);
  type Entry = (typeof sections)[keyof typeof sections][number];
  const categories = [...sections.settings, ...toolPages];
  function link([to, key, icon]: Entry) {
    return <a key={to} href={href(to, options)} aria-current={path === to ? 'page' : undefined}>
      <Icon name={icon} size={18}/>{t(to === '/manage/memory' ? 'nav.confirmed' : key)}
      {to === '/manage/suggestions' && !!pending && <span className="review-badge">{pending}</span>}
    </a>;
  }
  const memory = isKnowledge(path);
  if (section === 'monitor' || memory) {
    return <nav className="section-tabs scroll" aria-label={t(memory ? 'nav.projectMemory' : 'nav.taskMonitor')}
      ref={nav} onKeyDown={moveFocus}>
      {(memory ? knowledgePages : sections.monitor).map(link)}
    </nav>;
  }
  return <nav className="pref-nav" aria-label={t('nav.settings')} ref={nav}>
    <h2>{t('nav.settings')}</h2>
    <label className="pref-jump">
      <Icon name="down" size={18}/>
      <select aria-label={t('nav.settings')} value={path} onChange={event => {
        const next = categories.find(([url]) => url === event.target.value);
        if (next) location.hash = href(next[0], options);
      }}>
        {categories.map(([url, key]) => <option key={url} value={url}>{t(key)}</option>)}
      </select>
    </label>
    <div className="pref-categories scroll" onKeyDown={moveFocus}>
      {sections.settings.map(link)}
      <h3>{t('nav.tools')}</h3>
      {toolPages.map(link)}
    </div>
    <a className="pref-back" href={current ? href(`/session/${current.id}`) : href('/', options)}>
      <Icon name="back" size={16}/><span>{t('nav.backToWorkspace')}</span>
    </a>
  </nav>;
}
