export interface MemoryDraft { id: string; text: string; why: string }
export interface MemoryRecord {
  id: string; topic: string; text: string; source: string; pinned: boolean;
  history: Array<{ mark: 'you' | 'ok' | 'now' | 'write'; text: string; when: string }>;
  except: string; cues: string[]; verify: string; external: boolean;
  x: number; y: number; depth: number; label?: string;
}
export interface MemoryData {
  project: string; projects: string[]; records: MemoryRecord[]; drafts: MemoryDraft[];
}
export type MemoryAction = { type: 'memory'; project: string } & (
  | { op: 'project' }
  | { op: 'edit'; id: string; text: string }
  | { op: 'remember'; id: string; text: string; asSuggested?: boolean }
  | { op: 'pin'; id: string; pinned: boolean }
  | { op: 'delete'; id: string; confirmed: true }
  | { op: 'dismiss'; id?: string }
);
