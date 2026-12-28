import { useState } from 'react';
import { useBackend, useView } from '../backend/context';
import { LanguageSelector } from '../components/LanguageSelector';
import { Atom, Icon, IconButton } from '../components/ui';
import { useT } from '../i18n';
import { Home } from '../pages/home/Home';
import { Conversation } from '../pages/session/Conversation';
import { Sidebar } from './Sidebar';
import { TitleBar } from './TitleBar';
import { usePreferences } from './preferences';
import { href, useRoute, type Route } from './routes';
import { useTheme } from './theme';

function History({ id }: { id: string }) {
  const t = useT();
  const { snapshot, error } = useView('session', { id });
  if (!snapshot) return <main className="state-page" role="status">{error ?? t('common.loading')}</main>;
  return <main className="with-aside" data-ready>
    <h1 className="sr">{snapshot.data.name}</h1>
    <Conversation session={snapshot.data} readOnly={!snapshot.data.canControl} sequence={snapshot.seq}
      notice={!snapshot.data.items.length && <p className="mute">{t('nav.noReplies')}</p>}/>
  </main>;
}

/** Keep unfinished pages out of both navigation and direct hash routes. */
export function RuntimeApp() {
  const backend = useBackend();
  const t = useT();
  const theme = useTheme();
  usePreferences();
  const requested = useRoute();
  const route: Route = requested.id ? requested : { section: 'develop', path: '/', title: t('nav.projects') };
  const [collapsed, collapse] = useState(false);
  const [failed, fail] = useState(false);
  const { snapshot, error } = useView('projects', {});
  const projects = snapshot?.data ?? [];
  const available = projects.filter(p => p.id && p.available);
  const selected = available.find(p => p.id === requested.project) ?? available[0];
  const project = projects.find(p => p.sessions.some(s => s.id === route.id));
  const session = project?.sessions.find(s => s.id === route.id);
  async function forget(id: string) {
    const result = await backend.act({ type: 'forgetProject', id });
    fail(result.kind !== 'done');
    if (result.kind === 'done' && project?.id === id) location.hash = href('/');
  }
  return <div className="app">
    {!collapsed && <Sidebar projects={projects} route={route} theme={theme} forget={forget} collapse={() => collapse(true)}/>}
    <div className="main">
      <TitleBar live>
        {collapsed && <IconButton label={t('nav.expand')} icon="side" onClick={() => collapse(false)}/>}
        <div className="crumbs" data-tauri-drag-region>
          <Icon name="folder" size={16}/>{project?.name ?? t('nav.projects')}
          {session && <><span>/</span><span className="clip" aria-current="page">{session.name}</span></>}
        </div>
        {session?.status === 'term' && <span className="chip small">{t('nav.terminal')}</span>}
        {!session && selected && <LanguageSelector compact/>}
      </TitleBar>
      {failed && <p role="alert">{t('common.failed')}</p>}
      {session ? <History key={session.id} id={session.id}/> :
        selected?.id ? <Home live key={selected.id} project={selected.id} projects={available}/> :
        <main className="state-page" role="status" data-ready={snapshot || error ? true : undefined}>
          <Atom size={84}/>
          <h1 className="h2">{t(error ? 'nav.loadFailed' : !snapshot ? 'common.loading' : projects.length ? 'nav.projects' : 'nav.noProjects')}</h1>
          {snapshot && <p className="mute">{t(projects.length ? 'nav.chooseSession' : 'nav.openTerminal')}</p>}
          <LanguageSelector compact/>
        </main>}
    </div>
  </div>;
}
