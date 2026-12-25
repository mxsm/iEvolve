import type { Project, Session } from '../../domain/types';
import type { Action, Args, Backend, Data, Result, SessionEvent, Snapshot, View } from '../contract';
import { PROJECTS, SESSIONS } from './sessions';

function page<T>(rows: T[], { offset, limit }: { offset: number; limit: number }) {
  if (!Number.isInteger(offset) || offset < 0 || !Number.isInteger(limit) || limit < 1 || limit > 500) {
    throw new Error('分页范围无效');
  }
  return { rows: rows.slice(offset, offset + limit), total: rows.length, offset };
}

function summary({ files, output: _output, log: _log, ...session }: Session) {
  return { ...session, files: files.map(({ lines, ...file }) => ({ ...file, count: lines.length })) };
}

/** Every instance owns its data. Only UI preferences survive an application restart. */
export class SampleBackend implements Backend {
  private projects: Project[] = structuredClone(PROJECTS);
  private sessions = new Map(Object.entries(structuredClone(SESSIONS)));
  private events = new Map<string, SessionEvent[]>();
  private followers = new Set<(event: SessionEvent) => void>();
  private listeners = new Set<(view: View) => void>();

  private session(id: string) {
    const session = this.sessions.get(id);
    if (!session) throw new Error('找不到这个会话');
    return session;
  }

  private readers: { [V in View]: (args: Args<V>) => Data<V> } = {
    projects: ({ scene }) => scene === 'empty' ? [] : this.projects,
    session: ({ id }) => summary(this.session(id)),
    diff: args => page(this.session(args.id).files[args.file]?.lines ?? [], args),
    output: args => page(this.session(args.id).output, args),
    log: args => page(this.session(args.id).log, args),
  };

  async load<V extends View>(view: V, args: Args<V>): Promise<Snapshot<Data<V>>> {
    if (args.scene === 'slow') await new Promise(resolve => setTimeout(resolve, 1800));
    if (args.scene === 'failed') throw new Error('加载失败，请重试');
    const seq = 'id' in args && typeof args.id === 'string' ? this.events.get(args.id)?.length ?? 0 : 0;
    return { seq, data: structuredClone(this.readers[view](args)) };
  }

  onChanged(listener: (view: View) => void) {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  }

  follow(id: string, after: number, listener: (event: SessionEvent) => void) {
    const receive = (event: SessionEvent) => {
      if (event.id === id && event.seq > after) listener(event);
    };
    this.followers.add(receive);
    // Replay changes that arrived between taking the snapshot and subscribing.
    this.events.get(id)?.slice(after).forEach(receive);
    return () => { this.followers.delete(receive); };
  }

  private changed(id: string) {
    const history = this.events.get(id) ?? [];
    const event: SessionEvent = { id, seq: history.length + 1, kind: 'changed' };
    history.push(event);
    this.events.set(id, history);
    this.followers.forEach(receive => receive(event));
    this.listeners.forEach(refresh => refresh('projects'));
  }

  async act(action: Action): Promise<Result> {
    const session = this.sessions.get(action.id);
    if (!session) return { kind: 'refused', reason: '找不到这个会话' };
    const index = session.items.findIndex(item => item.kind === 'approval'
      && item.request.id === action.request && item.request.digest === action.digest);
    if (index < 0) return { kind: 'stale' };
    session.items[index] = { kind: 'text', text: action.allow ? '你允许了这一次下载，正在获取依赖。' : '你拒绝了下载，已停止，没有联网。' };
    session.running = action.allow;
    const entry = this.projects.flatMap(p => p.sessions).find(s => s.id === session.id);
    if (entry) entry.status = action.allow ? 'now' : 'bad';
    this.changed(session.id);
    return { kind: 'done' };
  }
}
