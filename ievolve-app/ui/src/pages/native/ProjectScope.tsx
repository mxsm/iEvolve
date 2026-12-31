import { useLayoutEffect, useRef, useState } from 'react';
import { href, type Route } from '../../app/routes';
import { useBackend } from '../../backend/context';
import type { Project } from '../../domain/generated';
import { useT } from '../../i18n';
import { actionProblem, ProjectPicker } from './Connections';

export function useProjectScope(projects: Project[], route: Route) {
  const t = useT();
  const backend = useBackend();
  const current = route.project ? projects.find(p => p.id === route.project) : projects[0];
  const project = current?.id;
  const epoch = useRef(0);
  const [opening, setOpening] = useState(false);
  const [problem, report] = useState('');
  const path = route.path;
  const unavailable = projects.length > 0 && !!route.project && !current;
  const change = (id: string) => {
    report('');
    location.hash = href(path, {project:id});
  };
  async function open() {
    if (opening) return;
    const token = epoch.current;
    setOpening(true);
    report('');
    try {
      const result = await backend.act({type:'chooseProject'});
      if (token !== epoch.current) return;
      if (result.kind !== 'done') { report(actionProblem(t,result)); return; }
      const next = (await backend.load('projects',{})).data.find(p => p.available && p.id)?.id;
      if (next && token === epoch.current) change(next);
    } catch { if (token === epoch.current) report(t('common.failed')); }
    finally { if (token === epoch.current) setOpening(false); }
  }

  useLayoutEffect(() => {
    setOpening(false);
    report('');
    return () => { epoch.current++; };
  }, [path, route.project]);

  const picker = (busy: boolean) => <ProjectPicker projects={projects} project={project} choose={change}
    open={() => void open()} disabled={busy || opening}/>;
  const alert = problem || unavailable ? <p role="alert" className="pref-error">
    {problem || t('memory.noneSelected')}
  </p> : null;
  return { current, project, picker, alert };
}
