import nativeEn from './locales/en/native.json';
import nativeZh from './locales/zh-CN/native.json';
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
import memoryEn from './locales/en/memory.json';
import memoryZh from './locales/zh-CN/memory.json';
import packsEn from './locales/en/packs.json';
import packsZh from './locales/zh-CN/packs.json';
import accessEn from './locales/en/access.json';
import accessZh from './locales/zh-CN/access.json';
import toolsEn from './locales/en/tools.json';
import toolsZh from './locales/zh-CN/tools.json';
import settingsEn from './locales/en/settings.json';
import settingsZh from './locales/zh-CN/settings.json';
import setupEn from './locales/en/setup.json';
import setupZh from './locales/zh-CN/setup.json';
import errorsEn from './locales/en/errors.json';
import errorsZh from './locales/zh-CN/errors.json';
import windowsEn from './locales/en/windows.json';
import windowsZh from './locales/zh-CN/windows.json';
import refusalsEn from './locales/en/refusals.json';
import refusalsZh from './locales/zh-CN/refusals.json';

export const resources = {
  en: { translation: {
    native: nativeEn,
    nav: navEn,
    common: commonEn,
    home: homeEn,
    session: sessionEn,
    approval: approvalEn,
    monitor: monitorEn,
    panel: panelEn,
    memory: memoryEn,
    packs: packsEn,
    access: accessEn,
    tools: toolsEn,
    settings: settingsEn,
    setup: setupEn,
    errors: errorsEn,
    windows: windowsEn,
    refusals: refusalsEn,
  } },
  'zh-CN': { translation: {
    native: nativeZh,
    nav: navZh,
    common: commonZh,
    home: homeZh,
    session: sessionZh,
    approval: approvalZh,
    monitor: monitorZh,
    panel: panelZh,
    memory: memoryZh,
    packs: packsZh,
    access: accessZh,
    tools: toolsZh,
    settings: settingsZh,
    setup: setupZh,
    errors: errorsZh,
    windows: windowsZh,
    refusals: refusalsZh,
  } },
};

declare module 'i18next' {
  interface CustomTypeOptions {
    resources: typeof resources.en;
    strictKeyChecks: true;
  }
}
