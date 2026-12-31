import type { Action } from './generated';

export type { SetupData } from './generated';
export type SetupAction = Extract<Action, { type: 'setup' }>;
