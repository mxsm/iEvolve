import { getLocale, subscribeLanguage } from '../i18n/language';
import en from '../i18n/locales/en/common.json';
import zh from '../i18n/locales/zh-CN/common.json';

/** Keep the splash independent of React DOM and the full application catalog. */
export function labelSplash(status: HTMLElement) {
  function update() {
    const locale = getLocale();
    const labels = locale === 'en' ? en : zh;
    document.documentElement.lang = locale;
    document.title = 'iEvolve · ' + labels.splash;
    status.textContent = labels.starting;
  }
  update();
  return subscribeLanguage(update);
}
