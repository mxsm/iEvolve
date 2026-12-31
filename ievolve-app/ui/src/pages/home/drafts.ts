import { useState, useSyncExternalStore } from 'react';
import type { ExecutorId, GrantMode, ModelChoice } from '../../domain/generated';
import type { Refused } from '../../backend/refusal';

export interface Draft {
  text?: string;
  files?: string[];
  skill?: string;
  pasted?: boolean;
  who: ExecutorId;
  mode: GrantMode;
  choice?: ModelChoice;
  original?: ModelChoice;
  omit: string[];
  plan: boolean;
  sending?: boolean;
  problem?: Refused | 'stale' | 'failed';
  caret?: [number,number];
}

// Owned by one RuntimeApp. Drafts are never serialized or shared between windows.
export class Drafts {
  private readonly byProject = new Map<string,Draft>();
  private readonly listeners = new Set<() => void>();
  subscribe = (listener:() => void) => {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  };
  read(project:string) { return this.byProject.get(project); }

  private write(project:string, draft?:Draft) {
    if (draft) this.byProject.set(project,draft);
    else this.byProject.delete(project);
    for (const listener of this.listeners) listener();
  }
  edit(project:string, initial:Draft, changes:Partial<Draft>) {
    const current = this.read(project) ?? initial;
    if (!current.sending) this.write(project,{...current,...changes});
  }
  forget(project:string) { this.write(project); }

  enableEditing(project:string) {
    const draft = this.read(project);
    if (draft && !draft.sending) this.write(project,{...draft,mode:'each'});
  }

  // Lock immediately, including while navigating away and back during start.
  // Only this request can clear its draft. Forgetting a project invalidates it.
  begin(project:string, draft:Draft) {
    const current = this.read(project);
    if (current?.sending || (current && current !== draft)) return;
    const locked = {...draft,sending:true};
    this.write(project,locked);
    return (problem?: Draft['problem']) => {
      if (this.read(project) !== locked) return false;
      this.write(project,problem ? {...draft,problem} : undefined);
      return true;
    };
  }
}

export function useDraft(project:string, initial:Draft, drafts?:Drafts) {
  const [local] = useState(() => new Drafts());
  const book = drafts ?? local;
  const draft = useSyncExternalStore(book.subscribe,() => book.read(project)) ?? initial;
  const update = (changes:Partial<Draft>) => book.edit(project,initial,changes);
  return { draft, update, begin:() => book.begin(project,draft) };
}
