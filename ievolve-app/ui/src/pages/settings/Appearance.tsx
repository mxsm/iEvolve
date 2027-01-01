import { usePreferences } from '../../app/preferences';
import { ZoomControl } from '../../app/Zoom';
import { ThemeEditor } from './ThemeEditor';
import { setTheme, useTheme } from '../../app/theme';
import { Icon, Segmented, Switch } from '../../components/ui';
import { useT } from '../../i18n';
import { MotionPreview, Themes } from './Display';
import { PreferencesSection } from './Preferences';

export function Appearance() {
  const t = useT();
  const { size, calm, startup, update } = usePreferences();
  const theme = useTheme();
  return <>
    <Themes current={theme} change={setTheme}/>
    <ThemeEditor/>
    <PreferencesSection heading={t('native.look')}>
      <ZoomControl/>
      <div className="pref-row">
        <Icon name="doc"/><span>{t('settings.textSize')}<small>{t('settings.fontNote')}</small></span>
        <Segmented label={t('settings.textSize')} options={[['small', t('settings.small')], ['normal', t('settings.normal')], ['large', t('settings.large')]]}
          value={size} onChange={size => update({ size })}/>
      </div>
      <div className="pref-row">
        <Icon name="pulse"/><span>{t('settings.reduceMotion')}<small>{t('settings.motionHint')}</small></span>
        <Switch on={calm} label={t('settings.reduceMotion')} onChange={calm => update({ calm })}/>
      </div>
      <div className="pref-row">
        <Icon name="desk"/><span>{t('common.splash')}<small>{t('settings.startupHint')}</small></span>
        <Switch on={startup} label={t('common.splash')} onChange={startup => update({ startup })}/>
      </div>
    </PreferencesSection>
    <MotionPreview reduced={calm}/>
  </>;
}
