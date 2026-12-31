import type { Route } from '../../app/routes';
import type { Project, SharedPreferences } from '../../domain/generated';
import { useT } from '../../i18n';
import { useProjectScope } from '../native/ProjectScope';
import { DeviceSettings } from './DeviceSettings';
import { NativeSettings } from './NativeSettings';
import { ProjectPreferences } from './ProjectPreferences';
type Props = {
  projects: Project[]; route: Route; prefs?: SharedPreferences; error?: string;
};

export function Shared({ projects, route, prefs, error }: Props) {
  const t = useT();
  const path = route.path;
  const { current, project, picker, alert } = useProjectScope(projects, route);
  return <>
      {alert}
      {!prefs ? <main className="state-page" role="status">{t(error ? 'settings.loadFailed' : 'common.loading')}</main> :
        path === '/settings/model' ? <NativeSettings projectName={current?.name} key={project} prefs={prefs} project={project} picker={picker}/> :
        path === '/settings/general' || path === '/settings/appearance'
          ? <DeviceSettings key={path} prefs={prefs} appearance={path === '/settings/appearance'} project={project}/> :
          <ProjectPreferences key={path + '/' + project} page={path} project={project} name={current?.name} picker={picker}/>}
  </>;
}
