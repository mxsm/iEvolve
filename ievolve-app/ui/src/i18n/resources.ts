import ennav from './locales/en/nav.json';
import zhnav from './locales/zh-CN/nav.json';
import encommon from './locales/en/common.json';
import zhcommon from './locales/zh-CN/common.json';

export const resources = {
  en: { translation: { nav: ennav, common: encommon } },
  'zh-CN': { translation: { nav: zhnav, common: zhcommon } },
};

declare module 'i18next' {
  interface CustomTypeOptions {
    resources: typeof resources.en;
    strictKeyChecks: true;
  }
}
