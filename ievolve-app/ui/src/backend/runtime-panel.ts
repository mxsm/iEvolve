import type { connectPanel, PanelState } from './windows';
import type { ApprovalRequest, TrayTask } from '../domain/generated';
import type { Snapshot } from './contract';
import { refreshLanguage } from '../i18n/language';
import { refused } from './refusal';
import { RuntimeBackend, type Invoke } from './runtime';

type Ticket = Pick<ApprovalRequest, 'session' | 'id' | 'digest'>;
function same(a: Ticket, b?: Ticket | null) {
  return a.session === b?.session && a.id === b.id && a.digest === b.digest;
}

/** Only the tray reads active controller labels. Neither panel gets the session catalog. */
export function runtimePanel(invoke: Invoke, kind: 'tray' | 'approval' = 'approval'):
  ReturnType<typeof connectPanel> & { refresh: () => void; reviewLatest: () => void } {
  const client = new RuntimeBackend(invoke);
  const listeners = new Set<() => void>();
  let state: PanelState | undefined;
  let reviewing: Ticket | undefined;
  let expired = false;
  let closed = false;
  let generation = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  function publish(next?: PanelState) {
    if (JSON.stringify(next) === JSON.stringify(state)) return;
    state = next;
    listeners.forEach(listener => listener());
  }

  function prompt(data: ApprovalRequest | null): PanelState {
    // A replacement cannot inherit a click or keyboard chord from the preceding review.
    if (reviewing && (expired || !same(reviewing, data))) {
      expired = true;
      const { session, id } = reviewing;
      return { tasks: [], readOnly: false, expired: { session, id, latest: !!data && !same(reviewing, data) } };
    }
    if (data && !document.hidden) reviewing = { session: data.session, id: data.id, digest: data.digest };
    return { tasks: [], readOnly: false, request: data ?? undefined };
  }

  async function update() {
    const version = ++generation;
    clearTimeout(timer);
    let next: PanelState;
    try {
      const { data } = await invoke('load_view', { request: { view: 'approval' } }) as Snapshot<ApprovalRequest | null>;
      if (closed || generation !== version) return;
      if (kind === 'approval') next = prompt(data);
      else {
        const active = await invoke('load_view', { request: { view: 'tray' } }) as Snapshot<TrayTask[]>;
        const tasks: PanelState['tasks'] = active.data.map(({ id, project, name, status, comparison }) =>
          ({ id, project, name, status: id === data?.session ? 'ask' : status, ...(comparison && { route: '/monitor/compare' as const }) }));
        if (data && !tasks.some(row => row.id === data.session)) {
          tasks.unshift({ id: data.session, project: data.who, name: data.task, status: 'ask' });
        }
        next = { readOnly: false, request: data ?? undefined, tasks };
      }
    } catch {
      next = { tasks: [], readOnly: false, unavailable: true };
    }
    if (closed || generation !== version) return;
    publish(next);
    if (!document.hidden) timer = setTimeout(update, 750);
  }

  function resume() {
    clearTimeout(timer);
    generation++;
    reviewing = undefined;
    expired = false;
    if (!document.hidden) {
      refreshLanguage();
      publish();
      void update();
    }
  }
  document.addEventListener('visibilitychange', resume);
  window.addEventListener('ievolve-panel-open', resume);
  void update();
  return {
    backend: {
      async load() { throw new Error('main_window_required'); },
      follow: () => () => {},
      onChanged: () => () => {},
      async act(action) {
        if (closed || action.type !== 'approve') return refused('main_window_required');
        const ticket = { session: action.id, id: action.request, digest: action.digest };
        if (document.hidden || !same(ticket, state?.request)) return { kind: 'stale' };
        const result = await client.act(action);
        if (!closed) {
          if (same(ticket, reviewing)) {
            if (result.kind === 'done') reviewing = undefined;
            else if (result.kind === 'stale') {
              expired = true;
              publish(prompt(null));
            }
          }
          void update();
        }
        return result;
      },
    },
    refresh() { if (!closed) void update(); },
    reviewLatest() {
      if (!closed && state?.expired?.latest) resume();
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
      window.removeEventListener('ievolve-panel-open', resume);
      listeners.clear();
    },
  };
}
