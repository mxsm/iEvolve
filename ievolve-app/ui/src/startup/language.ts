import { getLocale, subscribeLanguage } from '../i18n/language';
import en from '../i18n/locales/en/common.json';
import zh from '../i18n/locales/zh-CN/common.json';

/** Keep the splash independent of React DOM and the full application catalog. */
export function labelSplash(video: HTMLVideoElement, still: HTMLImageElement) {
  function update() {
    const locale = getLocale();
    const label = (locale === 'en' ? en : zh).splash;
    document.documentElement.lang = locale;
    document.title = 'iEvolve · ' + label;
    video.setAttribute('aria-label', label);
    still.alt = document.title;
  }
  update();
  return subscribeLanguage(update);
}
