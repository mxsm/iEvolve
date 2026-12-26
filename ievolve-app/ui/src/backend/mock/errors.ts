import type { ErrorAction, ErrorData, ErrorNotice } from '../../domain/errors';
import { getLocale } from '../../i18n/language';
import { resources } from '../../i18n/resources';
import type { Result } from '../contract';

const notices = [
  { id: 'model', tone: 'bad' },
  { id: 'timeout', tone: 'ask' },
  { id: 'isolation', tone: 'bad' },
  { id: 'terminal', tone: 'term' },
  { id: 'conflict', tone: 'ask' },
  { id: 'preview', tone: 'bad' },
  { id: 'signature', tone: 'bad' },
  { id: 'disk', tone: 'warn' },
] as const satisfies Pick<ErrorNotice, 'id' | 'tone'>[];

/** Keep choices rather than translated strings, including across live language changes. */
export class ErrorStore {
  private choices = new Map<string, number>();

  read(): ErrorData {
    const strings = resources[getLocale()].translation.errors;
    return notices.map(({ id, tone }) => {
      const copy = strings[id];
      const actions = [{ label: copy.primary, result: copy.primaryResult }];
      if ('secondary' in copy) actions.push({ label: copy.secondary, result: copy.secondaryResult });
      const selected = this.choices.get(id);
      return {
        id, tone, title: copy.title, place: copy.place, what: copy.what, now: copy.now, actions,
        result: selected === undefined ? undefined : actions[selected]?.result,
      };
    });
  }

  act({ id, index }: ErrorAction): Result {
    const notice = this.read().find(item => item.id === id);
    if (!Number.isInteger(index) || !notice?.actions[index]) return { kind: 'stale' };
    this.choices.set(id, index);
    return { kind: 'done' };
  }
}
