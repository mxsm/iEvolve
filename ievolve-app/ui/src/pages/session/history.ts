import type { SessionItem } from '../../domain/types';

type Step = Extract<SessionItem, { kind: 'step' }>;
type Call = Extract<SessionItem, { kind: 'step' | 'progress' }>;
type Operation = 'command' | 'search' | 'read' | 'edit' | 'tool';

export type Activity = {
  items: Call[];
  counts: Map<Operation, number>;
};

type Row = {
  index: number;
  key: string | number;
  activity?: Activity;
  edits?: Step[];
};

// Native tool starts carry a name and sometimes a panel link. A descriptive
// step, file summary or unknown tool (including delegation) ends the phase.
function operation(item: Step): Operation | undefined {
  if (item.icon !== 'eye' || item.detail || item.tail || item.add != null || item.del != null) return;
  switch (item.text) {
    case 'shell': case 'process': case 'run_check': return 'command';
    case 'search': case 'search_scope': case 'web_search': return 'search';
    case 'read': case 'read_range': return 'read';
    case 'edit': case 'write': return 'edit';
  }
}

function activityAt(items: SessionItem[], index: number): Activity | undefined {
  const activity: Activity = { items: [], counts: new Map() };
  const calls = new Set<number>();
  for (let i = index; i < items.length; i++) {
    const item = items[i]!;
    if (item.kind !== items[index]!.kind) break;
    let kind: Operation | undefined;
    if (item.kind === 'step') {
      kind = operation(item);
      if (!kind) break;
    } else if (item.kind === 'progress') {
      // A worker can report several updates for one numbered call. Only fold
      // updates for starts seen here. Keep failures, warnings and stops visible.
      const step = item.step;
      if (step.action === 'running' || step.action === 'completed') {
        if (!calls.has(step.value)) break;
      } else if (step.action === 'read' || step.action === 'search' || step.action === 'command' ||
                 step.action === 'edit' || step.action === 'tool') {
        calls.add(step.value);
        kind = step.action;
      } else break;
    } else break;
    if (kind) activity.counts.set(kind, (activity.counts.get(kind) ?? 0) + 1);
    activity.items.push(item);
  }
  return activity.items.length > 1 ? activity : undefined;
}

// A summary only replaces adjacent file links. Expanding it restores every original target.
function editsAt(items: SessionItem[], index: number) {
  const edits: Step[] = [];
  const files = new Set<string>();
  for (let i = index; i < items.length; i++) {
    const item = items[i]!;
    if (item.kind !== 'step' || item.icon !== 'edit' || !item.open?.startsWith('diff:')
      || item.detail || item.tail || files.has(item.open)) break;
    edits.push(item);
    files.add(item.open);
  }
  return edits.length > 1 ? edits : undefined;
}

// Group before virtualizing. Actions like skipMemory still need the original transcript index.
export function historyRows(items: SessionItem[], end: number) {
  const rows: Row[] = [];
  for (let index = 0; index < end;) {
    const item = items[index]!;
    const row: Row = { index, key: item.kind === 'progress' ? `progress-${item.seq}` : index };
    if (item.kind === 'step' && item.icon === 'edit') row.edits = editsAt(items, index);
    else if (item.kind === 'progress' || item.kind === 'step' && item.icon === 'eye') {
      row.activity = activityAt(items, index);
    }
    rows.push(row);
    index += row.activity?.items.length ?? row.edits?.length ?? 1;
  }
  return rows;
}
