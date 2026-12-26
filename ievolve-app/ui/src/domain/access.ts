export type Usage = 'auto' | 'manual' | 'off';
export type Policy = 'local' | 'listed' | 'any';

export interface Skill {
  name: string;
  origin: 'builtin' | 'user' | 'project';
  tokens: number;
  purpose: string;
  instructions: string;
  path: string;
  added: string;
  last: string;
  usage: Usage;
  script?: string;
  wants?: string;
}

export interface Connection {
  agentId?: string;
  agent: string;
  destination: string;
  host: string;
  count: number;
  status: 'granted' | 'revoked' | 'blocked' | 'pending';
  payload: string;
  vendor?: boolean;
  session?: string;
  blocked?: Array<{ host: string; count: number }>;
}

export interface AccessData {
  skills: Skill[];
  directoryTokens: number;
  policy: Policy;
  connections: Connection[];
  rules: Array<{ kind: 'ok' | 'ask' | 'bad'; title: string; items: string[] }>;
}

export type AccessAction =
  | { type: 'access'; op: 'usage'; name: string; usage: Usage }
  | { type: 'access'; op: 'create'; name: string; purpose: string; instructions: string }
  | { type: 'access'; op: 'policy'; policy: Policy }
  | { type: 'access'; op: 'permit'; host: string; agent: string; allow: boolean };
