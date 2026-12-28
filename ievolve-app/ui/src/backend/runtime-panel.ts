import type { connectPanel, PanelState } from './windows';
import type { ApprovalRequest } from '../domain/types';
import type { Snapshot } from './contract';
import { refreshLanguage } from '../i18n/language';
import { refused } from './refusal';
import { RuntimeBackend, type Invoke } from './runtime';

/** Auxiliary views get only the pending Rust prompt, never the session catalog. */
export function runtimePanel(invoke: Invoke): ReturnType<typeof connectPanel> {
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
      next = {
        readOnly: false,
        request: data ?? undefined,
        tasks: data ? [{ id: data.session, project: data.who, name: data.task, status: 'ask' }] : [],
      };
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
