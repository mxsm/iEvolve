import { useId } from 'react';
import { setLanguage, useLanguage, useT } from '../i18n';
import { Icon } from './ui';
import './language.css';

export function LanguageSelector() {
  const t = useT();
  const { choice, locale } = useLanguage();
  const id = useId();
  const names = { system: t('common.system'), 'zh-CN': t('common.simplifiedChinese'), en: t('common.english') };
  return <section className="settings-block language-settings">
    <h2 className="h2">{t('common.language')}</h2>
    <div className="language-row">
      <div className="language-description">
        <h3 id={id}>{t('common.displayLanguage')}</h3>
        <p className="small mute" id={id + '-hint'}>{t('common.languageHint')}</p>
      </div>
      <div className="segmented" role="radiogroup" aria-labelledby={id} aria-describedby={id + '-hint'}>
        {(['system', 'zh-CN', 'en'] as const).map(value =>
          <label key={value} lang={value === 'system' ? undefined : value}>
            <input type="radio" name={id} value={value} checked={choice === value} onChange={() => setLanguage(value)}/>
            <span>{choice === value && <Icon name="check" size={15}/>}{names[value]}</span>
          </label>)}
      </div>
    </div>
    {choice === 'system' && <p className="small mute" aria-live="polite">
      {t('common.currentLanguage', { language: names[locale] })}
    </p>}
  </section>;
}
