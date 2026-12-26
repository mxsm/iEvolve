import navEn from './locales/en/nav.json';
import navZh from './locales/zh-CN/nav.json';
import commonEn from './locales/en/common.json';
import commonZh from './locales/zh-CN/common.json';
import homeEn from './locales/en/home.json';
import homeZh from './locales/zh-CN/home.json';
import sessionEn from './locales/en/session.json';
import sessionZh from './locales/zh-CN/session.json';
import approvalEn from './locales/en/approval.json';
import approvalZh from './locales/zh-CN/approval.json';
import monitorEn from './locales/en/monitor.json';
import monitorZh from './locales/zh-CN/monitor.json';
import panelEn from './locales/en/panel.json';
import panelZh from './locales/zh-CN/panel.json';

export const resources = {
  en: { translation: {
    nav: navEn,
    common: commonEn,
    home: homeEn,
    session: sessionEn,
    approval: approvalEn,
    monitor: monitorEn,
    panel: panelEn,
  } },
  'zh-CN': { translation: {
    nav: navZh,
    common: commonZh,
    home: homeZh,
    session: sessionZh,
    approval: approvalZh,
    monitor: monitorZh,
    panel: panelZh,
  } },
};

declare module 'i18next' {
  interface CustomTypeOptions {
    resources: typeof resources.en;
    strictKeyChecks: true;
  }
}
