import { useLayoutEffect, useState } from 'react';
import { href, type Route } from '../../app/routes';
import { useBackend } from '../../backend/context';
import type { Project, SharedPreferences } from '../../domain/generated';
import { useT } from '../../i18n';
import { actionProblem, ProjectPicker } from '../native/Connections';
import { DeviceSettings } from './DeviceSettings';
import { NativeSettings } from './NativeSettings';
import { ProjectPreferences } from './ProjectPreferences';
type Props = {
  projects: Project[]; route: Route; prefs?: SharedPreferences; error?: string;
};

export function Shared({ projects, route, prefs, error }: Props) {
  const t = useT();
  const backend = useBackend();
  const current = projects.find(p => p.id === route.project) ?? projects[0];
  const project = current?.id;
  const [opening, setOpening] = useState(false);
  const [problem, report] = useState('');
  const path = route.path;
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
    report('');
  }, [path]);

  const picker = (busy: boolean) => <ProjectPicker projects={projects} project={project} choose={change}
    open={() => void open()} disabled={busy || opening}/>;
  return <>
      {problem && <p role="alert" className="pref-error">{problem}</p>}
      {!prefs ? <main className="state-page" role="status">{t(error ? 'settings.loadFailed' : 'common.loading')}</main> :
        path === '/settings/model' ? <NativeSettings prefs={prefs} project={project} picker={picker}/> :
        path === '/settings/general' || path === '/settings/appearance'
          ? <DeviceSettings key={path} prefs={prefs} appearance={path === '/settings/appearance'} project={project}/> :
          <ProjectPreferences key={path + '/' + project} page={path} project={project} name={current?.name} picker={picker}/>}
  </>;
}
