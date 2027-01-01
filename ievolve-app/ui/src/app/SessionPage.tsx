import { useView } from '../backend/context';
import { useT } from '../i18n';
import { ErrorCard } from '../components/ErrorCard';
import { Resolution } from '../pages/session/Resolution';
import { Workspace } from './Workspace';

type Props = { id: string; scene?: string; toolbar: HTMLElement | null; readOnly?: boolean };

export function SessionPage({ id, scene, toolbar, readOnly }: Props) {
  const t = useT();
  const { snapshot, error } = useView('session', { id, scene });
  if (!snapshot) return <main className="state-page" role="status">{error ?? t('common.loading')}</main>;
  return <Workspace key={scene} session={snapshot.data} toolbar={toolbar} readOnly={readOnly} scene={scene}
    initialPanel={scene === 'review' || scene === 'check' ? scene : undefined}
    notice={scene && ['model', 'timeout', 'commands'].includes(scene) && <ErrorCard id={scene}/>}
    extra={(item, open) => <Resolution item={item} id={id} onLog={() => open('log')}/>}/>;
}
