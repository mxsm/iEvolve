import type { Action, Args, Backend, Data, Result, SessionEvent, Snapshot, View } from './contract';
import { refused } from './refusal';

export type Invoke = (command: 'load_view' | 'act' | 'follow_session' | 'approve', args: Record<string, unknown>) => Promise<unknown>;

function cursor(n: number) {
  if (!Number.isSafeInteger(n) || n < 0) throw new Error('invalid_cursor');
  return n;
}

/** Poll serially. Cancelling a view also discards an in-flight answer. */
function poll(work: (active: () => boolean) => Promise<void>, interval: number) {
  let active = true;
  let timer: ReturnType<typeof setTimeout> | undefined;
  async function next() {
    try { await work(() => active); }
    finally { if (active) timer = setTimeout(next, interval); }
  }
  void next();
  return () => { active = false; clearTimeout(timer); };
}

export class RuntimeBackend implements Backend {
  private readonly listeners = new Set<(view: View) => void>();
  private stop?: () => void;
  private catalog?: string;
  constructor(private readonly invoke: Invoke) {}

  async load<V extends View>(view: V, args: Args<V>): Promise<Snapshot<Data<V>>> {
    const { scene: _scene, ...params } = args;
    const request = view === 'projects' || view === 'overview' || view === 'preferences' || view === 'userData' || view === 'onboarding'
      ? { view } : { view, args: params };
    const result = await this.invoke('load_view', { request }) as Snapshot<Data<V>>;
    cursor(result.seq);
    if (view === 'projects') this.catalog = JSON.stringify(result.data);
    return result;
  }

  async act(action: Action): Promise<Result> {
    try {
      if (action.type === 'approve') {
        const { id, request, digest, allow } = action;
        const result = await this.invoke('approve', { answer: { id, request, digest, allow } }) as Result;
        this.changed('session');
        this.changed('projects');
        return result;
      }
      const result = await this.invoke('act', { action }) as Result;
      if (result.kind === 'stale' && action.type === 'start') this.changed('home');
      if (action.type === 'updates') {
        this.changed('updates');
        this.changed('preferences');
        this.changed('projectAccess');
      }
      if (action.type === 'nativeConnection' || action.type === 'manageAccess' || action.type === 'projectSetting') {
        for (const view of ['nativeConnections', 'projectAccess', 'projectSettings', 'userData', 'home', 'session'] as const) this.changed(view);
      }
      if (action.type === 'inspectSandbox') this.changed('onboarding');
      if ((action.type === 'configure' || action.type === 'completeNativeSetup' || action.type === 'finishSetup' || action.type === 'reviewFiles') && result.kind !== 'refused') {
        this.changed('preferences');
        this.changed('home');
      }
      if (result.kind === 'done') this.changed('projects');
      if ('id' in action && action.type !== 'forgetProject') this.changed('session');
      return result;
    } catch { return refused('runtime_unavailable'); }
  }

  follow(id: string, after: number, listener: (event: SessionEvent) => void) {
    cursor(after);
    return poll(async active => {
      try {
        const event = await this.invoke('follow_session', { id, after }) as SessionEvent | null;
        if (!active() || !event || event.id !== id || event.kind !== 'changed' || cursor(event.seq) <= after) return;
        after = event.seq;
        listener(event);
      } catch {
        // Invalidate a stale session if it was erased, hidden or forgotten.
        if (active()) this.changed('session');
      }
    }, 400);
  }

  private changed(view: View) {
    for (const listener of this.listeners) listener(view);
  }

  onChanged(listener: (view: View) => void) {
    this.listeners.add(listener);
    this.stop ??= poll(async active => {
      let current: string;
      try {
        const result = await this.invoke('load_view', { request: { view: 'projects' } }) as Snapshot<Data<'projects'>>;
        current = JSON.stringify(result.data);
      } catch { current = 'unavailable'; }
      if (!active() || current === this.catalog) return;
      const initial = this.catalog === undefined;
      this.catalog = current;
      if (!initial) {
        this.changed('projects');
        this.changed('session');
      }
    }, 1000);
    return () => {
      this.listeners.delete(listener);
      if (!this.listeners.size) { this.stop?.(); this.stop = undefined; }
    };
  }
}
