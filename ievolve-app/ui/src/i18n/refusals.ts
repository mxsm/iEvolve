import type { TFunction } from 'i18next';
import type { Refusal } from '../backend/contract';
import { resources } from './resources';

const { actions, codes } = resources.en.translation.refusals;
const shared = {
  main_window_unavailable: 'windows.unavailable',
  main_window_required: 'windows.actInMain',
  setup_blocked: 'setup.blocked',
  setup_read_only: 'setup.denied',
  update_blocked: 'settings.updateAccess',
  update_unconfigured: 'settings.manualUpdate',
  update_failed: 'settings.updateFail',
  invalid_update: 'settings.updateFail',
  invalid_address: 'settings.addressInvalid',
} as const;
export type RefusalCode = keyof typeof codes | keyof typeof shared;

function known<T extends object>(catalog: T, key: string): key is Extract<keyof T, string> {
  return Object.hasOwn(catalog, key);
}

/** Only bundled keys may select translations. Never spread runtime details into i18next options. */
export function refusalText(t: TFunction, { code, details }: Refusal): string {
  if (known(shared, code)) return t(shared[code]);
  if (!known(codes, code)) return t('refusals.unknown', { code });
  const reason = t(`refusals.codes.${code}`, {
    provider: details.provider || t('refusals.provider'),
  });
  const { action, message, after } = details;
  if (!action || !known(actions, action)) return reason;
  const label = action === 'undo' && message ? t('refusals.undoMessage', { message })
    : action === 'events' && after ? t('refusals.eventsAfter', { after })
    : t(`refusals.actions.${action}`);
  return t('refusals.withAction', { action: label, reason });
}
