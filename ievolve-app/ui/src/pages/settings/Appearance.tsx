import { usePreferences } from '../../app/preferences';
import { setTheme, useTheme } from '../../app/theme';
import { Segmented, Switch } from '../../components/ui';
import { useT } from '../../i18n';
import './appearance.css';

export function Appearance() {
  const t = useT();
  const { size, calm, startup, update } = usePreferences();
  const theme = useTheme();
  return <section className="appearance" aria-label={t('settings.appearance')}>
    <h2 className="h2">{t('settings.appearance')}</h2>
    <div><span className="grow">{t('settings.theme')}</span>
      <Segmented label={t('settings.theme')} options={[['system', t('common.system')], ['dark', t('nav.dark')], ['light', t('nav.light')]]}
        value={theme} onChange={setTheme}/>
    </div>
    <div><span className="grow">{t('settings.textSize')}</span>
      <Segmented label={t('settings.textSize')} options={[['small', t('settings.small')], ['normal', t('settings.normal')], ['large', t('settings.large')]]}
        value={size} onChange={value => update({ size: value })}/>
    </div>
    <div><div className="grow">{t('settings.reduceMotion')}<p className="small mute">{t('settings.motionHint')}</p></div>
      <Switch on={calm} label={t('settings.reduceMotion')} onChange={value => update({ calm: value })}/>
    </div>
    <div><div className="grow">{t('common.splash')}<p className="small mute">{t('settings.startupHint')}</p></div>
      <Switch on={startup} label={t('common.splash')} onChange={value => update({ startup: value })}/>
    </div>
  </section>;
}
