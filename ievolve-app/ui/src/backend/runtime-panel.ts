import type { connectPanel, PanelState } from './windows';
import type { ApprovalRequest, TrayTask } from '../domain/generated';
import type { Snapshot } from './contract';
import { refreshLanguage } from '../i18n/language';
import { refused } from './refusal';
import { RuntimeBackend, type Invoke } from './runtime';

/** Only the tray reads active controller labels. Neither panel gets the session catalog. */
export function runtimePanel(invoke: Invoke, kind: 'tray' | 'approval' = 'approval'): ReturnType<typeof connectPanel> {
  const client = new RuntimeBackend(invoke);
  const listeners = new Set<() => void>();
  let state: PanelState | undefined;
  let closed = false;
  let generation = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  async function update() {
    const version = ++generation;
    clearTimeout(timer);
    let next: PanelState | undefined;
    try {
      const { data } = await invoke('load_view', { request: { view: 'approval' } }) as Snapshot<ApprovalRequest | null>;
      const tasks: PanelState['tasks'] = [];
      if (kind === 'tray') {
        const active = await invoke('load_view', { request: { view: 'tray' } }) as Snapshot<TrayTask[]>;
        for (const { id, project, name, status, comparison } of active.data) {
          tasks.push({ id, project, name, status, ...(comparison && { route: '/monitor/compare' }) });
        }
      }
      if (data && !tasks.some(row => row.id === data.session)) {
        tasks.unshift({ id: data.session, project: data.who, name: data.task, status: 'ask' });
      }
      next = { readOnly: false, request: data ?? undefined, tasks };
    } catch { /* Drop any old prompt if the host becomes unavailable. */ }
    if (closed || generation !== version) return;
    if (JSON.stringify(next) !== JSON.stringify(state)) {
      state = next;
      listeners.forEach(listener => listener());
    }
    if (!document.hidden) timer = setTimeout(update, 750);
  }
  function resume() {
    if (!document.hidden) {
      refreshLanguage();
      void update();
    }
  }
  document.addEventListener('visibilitychange', resume);
  void update();
  return {
    backend: {
      async load() { throw new Error('main_window_required'); },
      follow: () => () => {},
      onChanged: () => () => {},
      async act(action) {
        if (closed || action.type !== 'approve') return refused('main_window_required');
        const result = await client.act(action);
        if (!closed) void update();
        return result;
      },
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
    getSnapshot: () => state,
    navigate: () => {},
    close() {
      closed = true;
      clearTimeout(timer);
      document.removeEventListener('visibilitychange', resume);
      listeners.clear();
    },
  };
}
