import { createContext, useContext, useEffect, useState, useSyncExternalStore } from 'react';
import { getLocale, subscribeLanguage, tr } from '../i18n';
import type { Args, Backend, Data, Snapshot, View } from './contract';

export const BackendContext = createContext<Backend | null>(null);

export function useBackend() {
  const backend = useContext(BackendContext);
  if (!backend) throw new Error('缺少数据源');
  return backend;
}

type Load<T> = { key: string; snapshot?: Snapshot<T>; error?: string; pending?: boolean };

/** Ignore superseded loads. Events are invalidations, so a gap also reloads a full snapshot. */
export function useView<V extends View>(view: V, args: Args<V> | undefined, refresh?: string) {
  const backend = useBackend();
  // Refresh translated records in place. Diff annotations can change. Raw logs and output stay unchanged.
  const displayLanguage = useSyncExternalStore(subscribeLanguage, getLocale);
  const locale = view === 'log' || view === 'output' ? undefined : displayLanguage;
  const query = args === undefined ? '' : JSON.stringify(args);
  const key = view + query;
  const [result, set] = useState<Load<Data<V>>>({ key });
  useEffect(() => {
    if (!query) {
      // A paused preview must not revive a cached revision when the text returns to the same value.
      set(previous => previous.key === key ? previous : { key });
      return;
    }
    let generation = 0;
    let unfollow: (() => void) | undefined;
    const params: Args<V> = JSON.parse(query);
    const load = async () => {
      const current = ++generation;
      if (view === 'home' || view === 'nativeConnections') {
        set(previous => previous.key === key ? {...previous,pending:true} : {key,pending:true});
      }
      try {
        const snapshot = await backend.load(view, params);
        if (current !== generation) return;
        set({ key, snapshot });
        if (view === 'session' && 'id' in params && typeof params.id === 'string') {
          unfollow?.();
          unfollow = backend.follow(params.id, snapshot.seq, load);
        }
      } catch (error) {
        if (current === generation) set({ key, error: error instanceof Error ? error.message : tr('common.failed') });
      }
    };
    const off = backend.onChanged(changed => { if (changed === view) void load(); });
    void load();
    return () => { generation++; off(); unfollow?.(); };
  }, [backend, key, query, view, locale, refresh]);
  return result.key === key ? result : { key } as Load<Data<V>>;
}
