import type { Action } from './generated';

export type { McpTool, McpService, RepositoryService, Executor, ToolsData } from './generated';
export type ToolsAction = Extract<Action, { type: 'tools' }>;
