import { ErrorGallery } from '../components/ErrorCard';
import { useT } from '../i18n';
import { sections, href, type Path } from './routes';

export default function States({ errorsOnly = false }: { errorsOnly?: boolean }) {
  const t = useT();
  if (errorsOnly) return <main className="error-sheet scroll"><ErrorGallery/></main>;
  const screens: Array<[Path, string, string?]> = [
    ['/', t('common.home')], ['/', t('common.confirm'), 'confirm'],
    ['/session/order', t('common.development')], ['/session/tokio', t('common.approvalPending')], ['/session/export', t('common.webPreview')],
    ['/session/pay', t('common.interrupted')], ['/session/flag', t('common.recovery')],
    ...sections.manage.map(([path, name]): [Path, string, string] => [path, t('common.emptySection', { name: t(name) }), 'empty']),
    ...Object.values(sections).flat().map(([path, name]): [Path, string] => [path, t(name)]),
    ['/setup', t('common.firstRun')], ['/setup', t('common.sandboxUnavailable'), 'sandbox'],
    ['/session/order', t('common.unsafeText'), 'unsafe'], ['/session/order', t('common.longConversation'), 'long'],
    ['/session/order', t('common.largeDiff'), 'large'], ['/session/order', t('common.modelOffline'), 'model'],
    ['/session/order', t('common.timeout'), 'timeout'], ['/session/order', t('common.isolation'), 'isolation'],
    ['/session/order', t('common.terminal'), 'terminal'], ['/monitor/delivery', t('common.conflict'), 'conflict'],
    ['/session/export', t('common.previewFailed'), 'preview'], ['/settings/data', t('common.signature'), 'signature'],
    ['/', t('common.disk'), 'disk'], ['/', t('common.slow'), 'slow'], ['/', t('common.failed'), 'failed'], ['/', t('common.empty'), 'empty'],
  ];
  return <main className="page scroll">
    <h1 className="h1">{t('common.states')}</h1>
    <div className="actions">{screens.map(([path, title, scene]) => {
      const target = href(path, scene ? { scene } : {});
      return <a className="btn" key={target} href={target}>{title}</a>;
    })}</div>
    <a href="#/dev/states?scene=errors">{t('common.allErrors')}</a>
    <h2 className="h2">{t('common.windows')}</h2>
    <div className="actions">
      <a className="btn" href="approval.html">{t('common.approvalWindow')}</a>
      <a className="btn" href="tray.html">{t('common.tray')}</a>
      <a className="btn" href="splash.html">{t('common.splash')}</a>
    </div>
    <ErrorGallery/>
  </main>;
}
