import { useLayoutEffect, useRef, useState } from 'react';
import { href, type Route } from '../../app/routes';
import { TitleBar } from '../../app/TitleBar';
import { useBackend } from '../../backend/context';
import { Icon } from '../../components/ui';
import type { Project, SharedPreferences } from '../../domain/generated';
import { useT } from '../../i18n';
import { actionProblem, ProjectPicker } from '../native/Connections';
import { DeviceSettings } from './DeviceSettings';
import { NativeSettings } from './NativeSettings';
import { ProjectPreferences } from './ProjectPreferences';
import './navigation.css';

const categories = [
  ['/settings/general','native.general','sliders'],
  ['/settings/model','native.heading','cpu'],
  ['/settings/project','native.projectAccess','shield'],
  ['/settings/learning','native.learning','memory'],
  ['/settings/appearance','native.appearance','bell'],
  ['/settings/data','native.data','disk'],
] as const;

type Props = {
  projects: Project[]; route: Route; prefs?: SharedPreferences; error?: string; returnTo?: string;
};

export function Shared({ projects, route, prefs, error, returnTo }: Props) {
  const t = useT();
  const backend = useBackend();
  const current = projects.find(p => p.id === route.project) ?? projects[0];
  const project = current?.id;
  const options: Record<string,string> = project ? {project} : {};
  const [opening, setOpening] = useState(false);
  const [problem, report] = useState('');
  const nav = useRef<HTMLElement>(null);
  const path = route.path;
  const page = categories.find(([url]) => url === path) ?? categories[0];
  const change = (id: string) => {
    report('');
    location.hash = href(path, {project:id});
  };
  async function open() {
    if (opening) return;
    setOpening(true);
    report('');
    try {
      const result = await backend.act({type:'chooseProject'});
      if (result.kind !== 'done') { report(actionProblem(t,result)); return; }
      const next = (await backend.load('projects',{})).data.find(p => p.available && p.id)?.id;
      if (next) change(next);
    } catch { report(t('common.failed')); }
    finally { setOpening(false); }
  }

  useLayoutEffect(() => {
    nav.current?.querySelector('[aria-current]')?.scrollIntoView?.({block:'nearest',inline:'nearest'});
    report('');
  }, [path]);

  const picker = (busy: boolean) => <ProjectPicker projects={projects} project={project} choose={change}
    open={() => void open()} disabled={busy || opening}/>;
  const previous = current?.sessions.find(s => s.id === returnTo);
  return <div className="app pref-window" data-screen={path}>
    <nav className="pref-nav" aria-label={t('nav.settings')} ref={nav}>
      <h2 data-tauri-drag-region>{t('nav.settings')}</h2>
      <label className="pref-jump">
        <Icon name="down" size={17}/>
        <select aria-label={t('nav.settings')} value={path} onChange={event => {
          const next = categories.find(([url]) => url === event.target.value);
          if (next) location.hash = href(next[0],options);
        }}>
          {categories.map(([url,label]) => <option key={url} value={url}>{t(label)}</option>)}
        </select>
      </label>
      <div className="pref-categories scroll" onKeyDown={event => {
        if (event.altKey || event.ctrlKey || event.shiftKey || event.metaKey || event.nativeEvent.isComposing) return;
        const links = Array.from(event.currentTarget.querySelectorAll('a'));
        const at = links.indexOf(event.target as HTMLAnchorElement);
        const keys: Record<string,number> = {ArrowUp:at-1,ArrowLeft:at-1,ArrowDown:at+1,ArrowRight:at+1,Home:0,End:links.length-1};
        const next = keys[event.key];
        if (next === undefined || at < 0) return;
        event.preventDefault();
        links[(next + links.length) % links.length]?.focus();
      }}>
        {categories.map(([url, label, icon]) => <a key={url} href={href(url,options)}
          aria-current={path === url ? 'page' : undefined}><Icon name={icon}/>{t(label)}</a>)}
      </div>
      <a className="pref-back" href={previous ? href(`/session/${previous.id}`) : href('/',options)}>
        <Icon name="back" size={17}/>{t('native.back')}
      </a>
    </nav>
    <div className="main">
      <TitleBar live>
        <div className="crumbs" data-tauri-drag-region><Icon name={page[2]} size={16}/>{t(page[1])}</div>
        <a className="tool-btn small" href={href('/setup',options)}>{t('native.setup')}</a>
      </TitleBar>
      {problem && <p role="alert" className="pref-error">{problem}</p>}
      {!prefs ? <main className="state-page" role="status">{t(error ? 'settings.loadFailed' : 'common.loading')}</main> :
        path === '/settings/model' ? <NativeSettings prefs={prefs} project={project} picker={picker}/> :
        path === '/settings/general' || path === '/settings/appearance'
          ? <DeviceSettings key={path} prefs={prefs} appearance={path === '/settings/appearance'} project={project}/> :
          <ProjectPreferences key={path + '/' + project} page={path} project={project} name={current?.name} picker={picker}/>}
    </div>
  </div>;
}
