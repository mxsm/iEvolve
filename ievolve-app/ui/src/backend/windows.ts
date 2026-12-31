import type { ApprovalRequest, SessionSummary } from '../domain/types';
import { subscribeLanguage, tr } from '../i18n';
import { refreshLanguage } from '../i18n/language';
import type { Action, Backend, Result } from './contract';
import { refused } from './refusal';

/** The main webview owns all state. Auxiliary windows only see open tasks and the current prompt. */
export interface PanelState {
  tasks: Array<SessionSummary & { project: string }>;
  request?: ApprovalRequest;
  expired?: { session: string; id: string; latest: boolean };
  unavailable?: boolean;
  readOnly: boolean;
}

type Destination = '/' | '/monitor' | '/monitor/compare' | `/session/${string}`;
type Answer = Extract<Action, { type: 'approve' }>;
type Message =
  | { kind: 'hello' }
  | { kind: 'state'; state: PanelState }
  | { kind: 'navigate'; path: Destination }
  | { kind: 'answer'; token: string; answer: Answer }
  | { kind: 'result'; token: string; result: Result };

const channelName = 'ievolve-sample-windows';
const unavailable = () => refused('main_window_unavailable');

async function snapshot(backend: Backend): Promise<PanelState> {
  const [{ data: projects }, { data: setup }] = await Promise.all([
    backend.load('projects', {}), backend.load('setup', {}),
  ]);
  const tasks = projects.flatMap(project => project.sessions
    .filter(s => s.status !== 'done')
    .map(s => ({ ...s, project: project.name })));
  for (const task of tasks) {
    if (task.status !== 'ask' || task.route) continue;
    const { data } = await backend.load('session', { id: task.id });
    const prompt = data.items.find(item => item.kind === 'approval');
    if (prompt) return { tasks, request: prompt.request, readOnly: setup.readOnly };
  }
  return { tasks, readOnly: setup.readOnly };
}

function allowed(path: Destination, state?: PanelState) {
  return path === '/' || path === '/monitor' || path === '/monitor/compare' ||
    state?.tasks.some(task => !task.route && path === '/session/' + task.id);
}

export function serveWindows(backend: Backend, navigate: (path: Destination) => void) {
  const channel = new BroadcastChannel(channelName);
  let state: PanelState | undefined;
  let revision = 0;
  let closed = false;
  const send = (message: Message) => { if (!closed) channel.postMessage(message); };
  async function publish() {
    const current = ++revision;
    const next = await snapshot(backend);
    if (current !== revision) return;
    state = next;
    send({ kind: 'state', state });
  }

  channel.onmessage = async ({ data }: MessageEvent<Message>) => {
    if (data?.kind === 'hello') return publish();
    if (data?.kind === 'navigate' && allowed(data.path, state)) navigate(data.path);
    if (data?.kind !== 'answer' || typeof data.token !== 'string') return;
    const { answer, token } = data;
    const prompt = state?.request;
    if (!prompt || answer?.type !== 'approve' || typeof answer.allow !== 'boolean' ||
      answer.id !== prompt.session || answer.digest !== prompt.digest || answer.request !== prompt.id) {
      send({ kind: 'result', token, result: { kind: 'stale' } });
      return;
    }
    try {
      // Reconstruct the one permitted action. Never forward arbitrary messages into the backend.
      const result = await backend.act({
        type: 'approve', id: prompt.session, request: prompt.id, digest: prompt.digest, allow: answer.allow,
      });
      send({ kind: 'result', token, result });
    } catch {
      send({ kind: 'result', token, result: unavailable() });
    }
  };
  const off = backend.onChanged(view => {
    if (view === 'projects' || view === 'setup') void publish();
  });
  const unsubscribe = subscribeLanguage(() => { void publish(); });
  // Together with the panel's hello this covers either window starting first.
  void publish();
  return () => { closed = true; off(); unsubscribe(); channel.close(); };
}

export function connectPanel(preview = false) {
  const channel = new BroadcastChannel(channelName);
  const listeners = new Set<() => void>();
  const pending = new Map<string, (result: Result) => void>();
  let state: PanelState | undefined;
  let closed = false;
  let standalone: Backend | undefined;
  const send = (message: Message) => { if (!closed) channel.postMessage(message); };
  const update = (next: PanelState) => {
    state = next;
    listeners.forEach(listener => listener());
  };
  const unsubscribe = subscribeLanguage(async () => {
    const sample = standalone;
    if (!sample) return;
    const next = await snapshot(sample);
    if (!closed && standalone === sample) update(next);
  });
  function resume() {
    if (document.hidden) return;
    refreshLanguage();
    send({ kind: 'hello' });
  }
  if (typeof document !== 'undefined') document.addEventListener('visibilitychange', resume);
  channel.onmessage = ({ data }: MessageEvent<Message>) => {
    if (data?.kind === 'state') {
      standalone = undefined;
      update(data.state);
    }
    if (data?.kind === 'result') pending.get(data.token)?.(data.result);
  };
  send({ kind: 'hello' });

  // Standalone browser previews have no main window. Packaged windows must await the real host.
  if (import.meta.env.DEV && preview) setTimeout(async () => {
    if (closed || state) return;
    const { SampleBackend } = await import('./mock/sample');
    const sample = new SampleBackend();
    const initial = await snapshot(sample);
    if (!closed && !state) {
      standalone = sample;
      update(initial);
    }
  }, 300);

  // Reuse ApprovalCard without exposing any other view or action to a secondary window.
  const backend: Backend = {
    async load() { throw new Error(tr('windows.viewInMain')); },
    follow: () => () => {},
    onChanged: () => () => {},
    async act(action) {
      if (closed || action.type !== 'approve') return refused('main_window_required');
      if (standalone) {
        const sample = standalone;
        const result = await sample.act(action);
        const next = await snapshot(sample);
        if (standalone === sample) update(next);
        return result;
      }
      const token = crypto.getRandomValues(new Uint32Array(4)).join('-');
      return new Promise<Result>(resolve => {
        const timer = setTimeout(() => pending.get(token)?.(unavailable()), 5000);
        pending.set(token, result => {
          clearTimeout(timer);
          pending.delete(token);
          resolve(result);
        });
        send({ kind: 'answer', token, answer: action });
      });
    },
  };
  return {
    backend,
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
    getSnapshot: () => state,
    navigate: (path: Destination) => send({ kind: 'navigate', path }),
    close() {
      closed = true;
      unsubscribe();
      if (typeof document !== 'undefined') document.removeEventListener('visibilitychange', resume);
      channel.close();
      listeners.clear();
      pending.forEach(finish => finish(unavailable()));
    },
  };
}
