import { createContext, useContext, useEffect, useState } from 'react';
import type { Args, Backend, Data, Snapshot, View } from './contract';

export const BackendContext = createContext<Backend | null>(null);

export function useBackend() {
  const backend = useContext(BackendContext);
  if (!backend) throw new Error('缺少数据源');
  return backend;
}

type Load<T> = { key: string; snapshot?: Snapshot<T>; error?: string };

/** Ignore superseded loads. Events are invalidations, so a gap also reloads a full snapshot. */
export function useView<V extends View>(view: V, args: Args<V>) {
  const backend = useBackend();
  const query = JSON.stringify(args);
  const key = view + query;
  const [result, set] = useState<Load<Data<V>>>({ key });
  useEffect(() => {
    let generation = 0;
    let unfollow: (() => void) | undefined;
    const params: Args<V> = JSON.parse(query);
    const load = async () => {
      const current = ++generation;
      try {
        const snapshot = await backend.load(view, params);
        if (current !== generation) return;
        set({ key, snapshot });
        if (view === 'session' && 'id' in params && typeof params.id === 'string') {
          unfollow?.();
          unfollow = backend.follow(params.id, snapshot.seq, load);
        }
      } catch (error) {
        if (current === generation) set({ key, error: error instanceof Error ? error.message : '加载失败' });
      }
    };
    const off = backend.onChanged(changed => { if (changed === view) void load(); });
    void load();
    return () => { generation++; off(); unfollow?.(); };
  }, [backend, key, query, view]);
  return result.key === key ? result : { key } as Load<Data<V>>;
}
