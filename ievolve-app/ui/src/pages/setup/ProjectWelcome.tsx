import { href } from '../../app/routes';
import { LanguageSelector } from '../../components/LanguageSelector';
import { Atom, Button, Icon } from '../../components/ui';
import { useT } from '../../i18n';
import { useOpenFolder } from '../native/useOpenFolder';
import './first-run.css';

type Props = { loading: boolean; failed: boolean; unavailable: boolean; retry: () => void };

export function ProjectWelcome({ loading, failed, unavailable, retry }: Props) {
  const t = useT();
  const { browse, busy, error } = useOpenFolder(project => { location.hash = href('/', { project }); });
  return <main className="project-welcome scroll" data-ready={!loading || undefined}>
    <div>
      <Atom size={88}/>
      <h1 aria-live="polite">{t(failed ? 'nav.loadFailed' : loading ? 'common.loading' :
        unavailable ? 'memory.noneSelected' : 'nav.noProjects')}</h1>
      {failed ? <Button onClick={retry}><Icon name="again" size={16}/>{t('native.retry')}</Button> : !loading && <>
        <p>{t('native.projectIntro')}<br/>{t('native.reviewBeforeSending')}</p>
        <Button variant="primary" onClick={browse} disabled={busy}><Icon name="folderplus"/>{t('setup.chooseFolder')}</Button>
        {error && <p role="alert">{error}</p>}
        <a href={href('/settings/model')}>{t('native.setup')}<Icon name="right" size={15}/></a>
      </>}
      <LanguageSelector compact/>
    </div>
  </main>;
}
