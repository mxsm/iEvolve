import { href } from '../../app/routes';
import { themes } from '../../app/theme';
import { LanguageSelector } from '../../components/LanguageSelector';
import { Icon } from '../../components/ui';
import type { ExecutorId, SharedPreferences } from '../../domain/generated';
import { useT } from '../../i18n';
import { PreferencesSection, SelectField, Toggle, usePreferences } from './Preferences';

type Props = { prefs:SharedPreferences; appearance:boolean; project?:string };

export function DeviceSettings({ prefs, appearance, project }:Props) {
  const t = useT();
  const { save, saving, notice } = usePreferences(prefs);
  const values = prefs.values;
  const global = <span className="pref-scope">{notice}<span>{t('native.global')}</span></span>;
  const model = href('/settings/model',project ? {project} : {});
  function executor(id: string) {
    const executor = id as ExecutorId;
    void save({executor,mode:executor === 'native' ? values.mode : 'each'});
  }

  return <main className="preferences scroll" data-ready>
    <div className="pref-content" data-settings-form>
      <header className="pref-heading">
        <div><h1>{t(appearance ? 'native.appearance' : 'native.general')}</h1>
          <p>{t(appearance ? 'native.appearanceDescription' : 'native.generalDescription')}</p>
        </div>
      </header>
      {appearance ? <>
        <PreferencesSection heading={t('native.look')} scope={global}>
          <SelectField title={t('settings.theme')} icon="sun" value={values.theme} disabled={saving}
            change={theme => void save({theme})}>
            {themes.map(th => <option key={th.key} value={th.key}>{t(th.name)}</option>)}
          </SelectField>
          <SelectField title={t('settings.textSize')} icon="doc" value={String(values.size)} disabled={saving}
            change={size => void save({size:Number(size)})}>
            {[90,100,110,125].map(n => <option value={n} key={n}>{n}%</option>)}
          </SelectField>
          <Toggle title={t('settings.reduceMotion')} icon="pulse" value={values.reduceMotion} disabled={saving}
            change={reduceMotion => void save({reduceMotion})}/>
        </PreferencesSection>
        <PreferencesSection heading={t('native.alerts')}>
          <Toggle title={t('settings.notifyApproval')} icon="bell" value={values.notifyApproval} disabled={saving}
            change={notifyApproval => void save({notifyApproval})}/>
          <Toggle title={t('settings.taskFinished')} icon="check" value={values.notifyCompletion} disabled={saving}
            change={notifyCompletion => void save({notifyCompletion})}/>
          <Toggle title={t('settings.taskFailed')} icon="warn" value={values.notifyFailure} disabled={saving}
            change={notifyFailure => void save({notifyFailure})}/>
        </PreferencesSection>
      </> : <>
        <LanguageSelector/>
        <PreferencesSection heading={t('native.behavior')} scope={global}>
          <SelectField title={t('settings.sendKey')} icon="arrow" value={values.modifiedEnter ? 'modified' : 'plain'}
            disabled={saving} change={v => void save({modifiedEnter:v === 'modified'})}>
            <option value="plain">Enter</option><option value="modified">Ctrl+Enter</option>
          </SelectField>
          <SelectField title={t('settings.during')} icon="compose" value={values.queue ? 'queue':'steer'}
            disabled={saving} change={v => void save({queue:v === 'queue'})}>
            <option value="steer">{t('settings.steer')}</option><option value="queue">{t('settings.queue')}</option>
          </SelectField>
          <a className="pref-row" href={model}>
            <Icon name="cpu"/><span>{t('native.heading')}<small>{t('native.subtitle')}</small></span><Icon name="right" size={16}/>
          </a>
        </PreferencesSection>
        <PreferencesSection heading={t('native.desktop')}>
          <Toggle title={t('settings.tray')} icon="panel" value={values.closeToTray} disabled={saving}
            change={closeToTray => void save({closeToTray})}/>
          <SelectField title={t('settings.defaultExecutor')} icon="agent" value={values.executor}
            disabled={saving || values.startup !== 'checked'} change={executor}>
            <option value="native">{t('home.native')}</option><option value="dsh">DSH</option>
            <option value="codex">Codex</option><option value="pi">Pi</option>
          </SelectField>
        </PreferencesSection>
        <p className="pref-help small">{t('native.pageMode')}</p>
      </>}
    </div>
  </main>;
}
