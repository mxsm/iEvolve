import type { RefusalCode } from '../i18n/refusals';
import type { Result } from './contract';

export type Refused = Extract<Result, { kind: 'refused' }>;

export function refused(code: RefusalCode): Refused {
  return { kind: 'refused', reason: { code, details: {} } };
}
