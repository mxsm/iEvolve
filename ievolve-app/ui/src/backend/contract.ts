import type { DiffLine, ExecutorId, FileDiff, GrantMode, LogLine, Preflight, Project, Session } from '../domain/types';
import type { Comparison, Delivery, Overview } from '../domain/monitor';

import type { Pack } from '../domain/packs';
import type { MemoryAction, MemoryData } from '../domain/memory';
import type { ToolsAction, ToolsData } from '../domain/tools';
import type { AccessAction, AccessData } from '../domain/access';

import type { SettingsAction, SettingsData } from '../domain/settings';
import type { SetupAction, SetupData } from '../domain/setup';
import type { ErrorAction, ErrorData } from '../domain/errors';

export type SessionView = Omit<Session, 'files' | 'output' | 'log'> & {
  files: Array<Omit<FileDiff, 'lines'> & { count: number }>;
};
export type Page<T> = { rows: T[]; offset: number; total: number };
type Range = { id: string; offset: number; limit: number };

export interface Views {
  settings: [args: object, data: SettingsData];
  setup: [args: object, data: SetupData];
  errors: [args: object, data: ErrorData];
  packs: [args: object, data: Pack[]];
  memory: [args: object, data: MemoryData];
  tools: [args: object, data: ToolsData];
  access: [args: object, data: AccessData];
  overview: [args: object, data: Overview];
  delivery: [args: object, data: Delivery];
  compare: [args: object, data: Comparison];
  home: [args: { project?: string; text?: string }, data: Preflight];
  projects: [args: object, data: Project[]];
  session: [args: { id: string }, data: SessionView];
  diff: [args: Range & { file: number }, data: Page<DiffLine>];
  output: [args: Range, data: Page<string>];
  log: [args: Range, data: Page<LogLine>];
}
export type View = keyof Views;
export type Args<V extends View> = Views[V][0] & { scene?: string };
export type Data<V extends View> = Views[V][1];
export type Snapshot<T> = { seq: number; data: T };
export type SessionEvent = { seq: number; id: string; kind: 'changed' };
export type Action =
  | SetupAction | SettingsAction | ErrorAction
  | MemoryAction | ToolsAction | AccessAction
  | { type: 'pack'; name: string; enabled: boolean }
  | { type: 'extra'; decision: 'keep' | 'remove' }
  | { type: 'choose'; who: string }
  | { type: 'comment'; id: string; file: number; line: number; text: string; scene?: string }
  | { type: 'resolve'; id: string; choice: number }
  | { type: 'start'; text: string; project: string; who: ExecutorId; mode: GrantMode }
  | { type: 'message'; id: string; text: string; queue: boolean }
  | { type: 'queue'; id: string; send: boolean }
  | { type: 'interrupt'; id: string }
  | { type: 'skipMemory'; id: string; index: number }
  | { type: 'approve'; id: string; request: string; digest: string; allow: boolean };
export type Result =
  | { kind: 'done'; session?: string }
  | { kind: 'refused'; reason: string }
  | { kind: 'stale' };

export interface Backend {
  load<V extends View>(view: V, args: Args<V>): Promise<Snapshot<Data<V>>>;
  act(action: Action): Promise<Result>;
  follow(id: string, after: number, listener: (event: SessionEvent) => void): () => void;
  onChanged(listener: (view: View) => void): () => void;
}
