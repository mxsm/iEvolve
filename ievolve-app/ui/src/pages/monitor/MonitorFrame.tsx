import { useEffect, useState, type ReactNode } from 'react';
import { href, type Route } from '../../app/routes';
import { Icon } from '../../components/ui';
import { useT } from '../../i18n';
import { getLocale } from '../../i18n/language';
import { SectionFrame } from '../../app/SectionFrame';
import './monitor.css';

function LocalTime() {
  const t = useT();
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const timer = setTimeout(() => setNow(new Date()), 60000 - now.getTime() % 60000);
    return () => clearTimeout(timer);
  }, [now]);
  return <time dateTime={now.toISOString()} className="small mute">
    <Icon name="clock" size={15}/>{t('monitor.localTime')}
    <span>{now.toLocaleTimeString(getLocale(), { hour: '2-digit', minute: '2-digit', hour12: false })}</span>
  </time>;
}

export function MonitorFrame({ route, project, navigation, children }: {
  route: Route; project?: string; navigation: ReactNode; children: ReactNode;
}) {
  const t = useT();
  return <SectionFrame page={route.path} title={t('nav.taskMonitor')} navigation={navigation} aside={<LocalTime/>}
    action={route.path !== '/monitor/compare' && <a className="btn primary" href={href('/monitor/compare', project ? { project } : {})}>
      {t('monitor.compareNow')}
    </a>}>
    {children}
  </SectionFrame>;
}
