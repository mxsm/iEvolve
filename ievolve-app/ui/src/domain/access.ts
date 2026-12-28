import type { Action } from './generated';

export type { Usage, Policy, Skill, Connection, AccessData } from './generated';
export type AccessAction = Extract<Action, { type: 'access' }>;
