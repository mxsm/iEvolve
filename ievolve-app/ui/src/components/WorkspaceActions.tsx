import { href, useRoute } from '../app/routes';
import { setLanguage, useLanguage, useT } from '../i18n';
import { Icon, Menu } from './ui';

function LanguageItems({ close }: { close: () => void }) {
  const t = useT();
  const { choice } = useLanguage();
  const names = { system: t('common.system'), 'zh-CN': t('common.simplifiedChinese'), en: t('common.english') };
  return <div role="group" aria-label={t('common.displayLanguage')}>
    <span className="small mute">{t('common.displayLanguage')}</span>
    {(['system', 'zh-CN', 'en'] as const).map(value =>
      <button key={value} role="menuitemradio" aria-checked={choice === value}
        lang={value === 'system' ? undefined : value} onClick={() => { setLanguage(value); close(); }}>
        <span className="grow">{names[value]}</span>
        {choice === value && <Icon name="check" size={16}/>}
      </button>)}
  </div>;
}

export function WorkspaceActions({ home, live, readOnly, project: sessionProject }: { project?: string; home?: boolean; live?: boolean; readOnly?: boolean }) {
  const t = useT();
  const route = useRoute();
  const project = sessionProject ?? route.project;
  const options: Record<string,string> = live && project ? {project} : {};
  return <Menu label={t('nav.workspaceActions')} trigger={home ? <Icon name="more" size={17} width={3}/> : <Icon name="down" size={13}/>}
    className={home ? 'icon-btn' : 'icon-btn s'} placement={home ? 'up' : 'down'}>
    {close => <>
      <a role="menuitem" href={href('/setup', live ? {...options,scene:'access'} : {})} onClick={close}>
        <Icon name="shieldok" size={16}/>{live ? t('common.startupChecks') : t('nav.localAccess')}
        {!live && <span className={readOnly ? 'c-sun' : 'c-ok'}>{t(readOnly ? 'nav.viewOnly' : 'nav.enabled')}</span>}
      </a>
      <a role="menuitem" href={href(live ? '/settings/model' : '/settings/general', options)} onClick={close}><Icon name="gear" size={16}/>{t('nav.settings')}</a>
      {home && <LanguageItems close={close}/>}
    </>}
  </Menu>;
}
