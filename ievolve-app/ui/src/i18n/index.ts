import i18n from 'i18next';
import { initReactI18next, useTranslation } from 'react-i18next';
import { getLocale, subscribeLanguage } from './language';
import { resources } from './resources';

export { getLocale, resolveLanguage, setLanguage, subscribeLanguage, useLanguage } from './language';
export type { Language, Locale } from './language';
export { formatDate, formatNumber, formatTime } from './format';
export { refusalText } from './refusals';

// Resources are embedded in the executable. Initialize before React renders any text.
void i18n.use(initReactI18next).init({
  resources,
  lng: getLocale(),
  fallbackLng: 'zh-CN',
  load: 'currentOnly',
  initAsync: false,
  interpolation: { escapeValue: false, skipOnVariables: true },
  react: { useSuspense: false },
});
if (typeof document !== 'undefined') document.documentElement.lang = getLocale();
const unsubscribe = subscribeLanguage(() => {
  if (typeof document !== 'undefined') document.documentElement.lang = getLocale();
  if (i18n.language !== getLocale()) void i18n.changeLanguage(getLocale());
});
import.meta.hot?.dispose(unsubscribe);

export const tr = i18n.t.bind(i18n);
export function useT() {
  return useTranslation().t;
}
