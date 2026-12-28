import type { Action } from './generated';

export type { ErrorNotice, ErrorData } from './generated';
export type ErrorAction = Extract<Action, { type: 'error' }>;
