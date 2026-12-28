import type { Action } from './generated';

export type { MemoryDraft, MemoryRecord, MemoryData } from './generated';
export type MemoryAction = Extract<Action, { type: 'memory' }>;
