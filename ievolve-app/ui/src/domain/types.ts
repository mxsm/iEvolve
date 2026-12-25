// Data shapes shown by the UI. While the kernel does not exist yet these are the
// draft of its contract; later they will be generated from Rust.
import type { IconName } from '../components/icon-paths';


export type Status = 'now' | 'ask' | 'bad' | 'term' | 'done';
export type ExecutorId = 'native' | 'codex' | 'dsh' | 'all';
export type GrantMode = 'read' | 'each' | 'auto';

export interface SessionSummary { id: string; name: string; status: Status; when?: string; route?: '/monitor/compare' }
export interface Project { name: string; sessions: SessionSummary[] }

export interface DiffLine { n?: number; sign: '' | '+' | '-'; text: string; note?: string }
export interface FileDiff { dir: string; name: string; add: number; del: number; why: string; lines: DiffLine[] }

export interface Criterion { name: string; from: string; how?: string; state: 'ok' | 'now' | 'bad' | 'idle' }
export interface CarriedItem { kind: 'mem' | 'pack'; text: string; note: string; local?: boolean }
export interface Preflight {
  sample: string;
  criteria: Array<{ name: string; from: string; how: string; mark: 'you' | 'mem' | 'folder' }>;
  carried: CarriedItem[];
}

export interface ApprovalRequest {
  id: string; digest: string; session: string; who: string; task: string; title: string; short: string;
  /** Facts computed by the program, never text written by the model. */
  facts: Array<{ label: string; value: string; code?: boolean }>;
  claim: string;
}
export interface BrokenRun { title: string; facts: Array<[string, string]>; ways: Array<{ title: string; note: string; action: string; result: string; next?: string }> }
export interface Recovery {
  title: string; note: string;
  steps: Array<{ state: 'ok' | 'again' | 'ask'; verb: string; what: string; result: string }>;
  files: FileDiff[]; footnote: string;
}

export type SessionItem =
  | { kind: 'user'; text: string; quote?: { icon: IconName; label: string } }
  | { kind: 'text'; text: string }
  | { kind: 'by'; who: string }
  | { kind: 'earlier'; text: string }
  | { kind: 'step'; icon: 'eye' | 'edit' | 'ok' | 'bad' | 'now'; text: string; add?: number; del?: number; tail?: string; detail?: string[]; open?: string }
  | { kind: 'memory'; text: string; used: string; skipped: string }
  | { kind: 'approval'; request: ApprovalRequest }
  | { kind: 'broken'; run: BrokenRun }
  | { kind: 'recovery'; recovery: Recovery };

export type PanelTab = 'diff' | 'term' | 'check' | 'preview' | 'log';
export interface CommandRun { cmd: string; result: string; state: 'ok' | 'bad' | 'now' }
export interface LogLine { at: string; text: string; bad?: boolean }

export interface Session {
  id: string; project: string; name: string; note?: string; who: ExecutorId; mode: GrantMode;
  checks: { passed: number; running: number; total: number };
  usage: string; running: boolean; items: SessionItem[];
  hint: string; queued?: string;
  tabs: PanelTab[]; panelOpen: boolean; diffNote?: string;
  preview?: { title: string; columns: string[]; rows: string[][]; action: string };
  files: FileDiff[]; commands: CommandRun[]; output: string[]; log: LogLine[];
  criteria: Criterion[]; carried: CarriedItem[]; scope: Array<{ icon: IconName; text: string }>;
}
