export interface McpTool {
  name: string;
  description: string;
  claimed: string;
  registered?: string;
  readOnly?: boolean;
}

export interface McpService {
  id: string;
  name: string;
  location: string;
  tools: McpTool[];
}

export interface RepositoryService {
  name: string;
  source: string;
  command: string;
  requested: string[];
  granted: string[];
  state: 'pending' | 'running' | 'disabled';
}

export interface Executor {
  id: string;
  name: string;
  status: string;
  version: string;
  work: string;
  sandbox: string[];
  permitted: string;
  excluded: string[];
  note?: string;
  level: 1 | 2 | 3 | 4;
  budgets: Array<{ text: string; unknown?: boolean }>;
  update?: string;
  tested?: boolean;
  setup?: string;
}

export interface ToolsData {
  executors: Executor[];
  services: McpService[];
  repository?: RepositoryService;
  availableService?: McpService;
  availableExecutor?: Executor;
}

export type ToolsAction =
  | { type: 'tools'; op: 'approve'; command: string; granted: string[] }
  | { type: 'tools'; op: 'disable' | 'review' | 'addService' | 'addExecutor' }
  | { type: 'tools'; op: 'trial' | 'upgrade'; name: string };
