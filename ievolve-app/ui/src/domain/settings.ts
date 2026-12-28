import type { Action } from './generated';

export type { ModelProfile, SettingsData } from './generated';
export type SettingsAction = Extract<Action, { type: 'settings' }>;
