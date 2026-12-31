import { useLayoutEffect, useRef, type ReactNode } from 'react';

export function RecordList<T extends { id: string }>({ title, entries, selected, select, children, className }: {
  title: string;
  entries: T[];
  selected: string;
  select: (id: string) => void;
  children: (entry: T) => ReactNode;
  className?: string;
}) {
  const current = selected || entries[0]?.id;
  const list = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = list.current;
    const active = el?.querySelector<HTMLButtonElement>('[aria-pressed=true]');
    if (!el || !active) return;
    const bounds = el.getBoundingClientRect();
    const rect = active.getBoundingClientRect();
    if (rect.top < bounds.top) el.scrollTop -= bounds.top - rect.top;
    if (rect.bottom > bounds.bottom) el.scrollTop += rect.bottom - bounds.bottom;
  }, [selected]);
  return <section className="record-list" aria-label={title}>
    <h2 className="h2">{title}</h2>
    <div className="scroll" ref={list} onKeyDown={event => {
      if (event.altKey || event.metaKey || event.ctrlKey || event.nativeEvent.isComposing) return;
      const at = entries.findIndex(row => row.id === current);
      const next = { ArrowUp: at - 1, ArrowDown: at + 1, Home: 0, End: entries.length - 1 }[event.key];
      if (next === undefined) return;
      event.preventDefault();
      const row = entries[next];
      if (!row) return;
      select(row.id);
      event.currentTarget.querySelectorAll('button')[next]?.focus();
    }}>
      {entries.map(entry => <button key={entry.id} className={className} aria-pressed={selected === entry.id}
        tabIndex={current === entry.id ? 0 : -1} onClick={() => select(entry.id)}>
        {children(entry)}
      </button>)}
    </div>
  </section>;
}
