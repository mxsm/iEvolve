import { useState } from 'react';
import { ZoomControl } from '../../app/Zoom';
import { ThemeEditor } from './ThemeEditor';
import { useStartupAnimation } from '../../app/preferences';
import type { ExecutorId, SharedPreferences } from '../../domain/generated';
import { useT } from '../../i18n';
import { AppearanceLink, MotionPreview, SessionDefaults, Themes } from './Display';
import { PageHeading, PreferencesSection, SelectField, Toggle, usePreferences } from './Preferences';

type Props = { prefs: SharedPreferences; appearance: boolean; project?: string };

export function DeviceSettings({ prefs, appearance, project }: Props) {
  const t = useT();
  const { save, saving, notice } = usePreferences(prefs);
  const values = prefs.values;
  const animation = useStartupAnimation();
  const [failed, fail] = useState(false);
  function executor(id: string) {
    const executor = id as ExecutorId;
    void save({ executor, mode: executor === 'native' ? values.mode : 'each' });
  }
  return <main className="preferences scroll" data-ready>
    <div className="pref-content" data-settings-form>
      <PageHeading title={t(appearance ? 'nav.appearance' : 'nav.general')}
        detail={t(appearance ? 'settings.lookDescription' : 'settings.globalDefaults')} notice={notice}/>
      {appearance ? <>
        <Themes current={values.theme} busy={saving} change={theme => void save({ theme })}/>
        <ThemeEditor/>
        <PreferencesSection heading={t('native.look')}>
          <ZoomControl/>
          <SelectField title={t('settings.textSize')} icon="doc" note={t('settings.fontNote')}
            value={String(values.size)} disabled={saving} change={size => void save({ size: Number(size) })}>
            {[90,100,110,125].map(n => <option value={n} key={n}>{n}%</option>)}
          </SelectField>
          <Toggle title={t('settings.reduceMotion')} icon="pulse" note={t('settings.motionHint')} value={values.reduceMotion}
            disabled={saving} change={reduceMotion => void save({ reduceMotion })}/>
          <Toggle title={t('common.splash')} icon="desk" note={t('settings.startupHint')} value={animation.startup}
            disabled={saving} change={value => fail(!animation.change(value))}/>
          {failed && <p role="alert" className="pref-error small">{t('common.failed')}</p>}
        </PreferencesSection>
        <PreferencesSection heading={t('native.alerts')}>
          <Toggle title={t('settings.notifyApproval')} icon="bell" value={values.notifyApproval} disabled={saving}
            change={notifyApproval => void save({ notifyApproval })}/>
          <Toggle title={t('settings.taskFinished')} icon="check" value={values.notifyCompletion} disabled={saving}
            change={notifyCompletion => void save({ notifyCompletion })}/>
          <Toggle title={t('settings.taskFailed')} icon="warn" value={values.notifyFailure} disabled={saving}
            change={notifyFailure => void save({ notifyFailure })}/>
        </PreferencesSection>
        <MotionPreview reduced={values.reduceMotion}/>
      </> : <>
        <SessionDefaults values={values} project={project} model={values.model} save={save} busy={saving}/>
        <PreferencesSection heading={t('native.desktop')}>
          <Toggle title={t('settings.tray')} icon="desk" note={t('settings.trayNote')} value={values.closeToTray}
            disabled={saving} change={closeToTray => void save({ closeToTray })}/>
          <SelectField title={t('settings.defaultExecutor')} icon="agent" value={values.executor}
            disabled={saving || values.startup !== 'local'} change={executor}>
            <option value="native">{t('home.native')}</option><option value="dsh">DSH</option>
            <option value="codex">Codex</option><option value="pi">Pi</option>
          </SelectField>
        </PreferencesSection>
        <p className="pref-help small">{t('native.pageMode')}</p>
        <AppearanceLink project={project}/>
      </>}
    </div>
  </main>;
}
