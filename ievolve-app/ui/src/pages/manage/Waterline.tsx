import { memo, useRef, type KeyboardEvent } from 'react';
import { formatNumber, useT } from '../../i18n';
import type { MemoryRecord } from '../../domain/memory';
import './memory.css';

type Point = Pick<MemoryRecord, 'id' | 'topic' | 'text' | 'depth' | 'pinned' | 'x' | 'y' | 'label'>;
type MapProps = { records: Point[]; item: Point; select: (id: string) => void };

function position(record: Point) {
  return (record.pinned && record.depth ? 4 + record.y % 23 : record.y) + '%';
}

export const Waterline = memo(function Waterline({ records, item, select }: MapProps) {
  const t = useT();
  const plot = useRef<SVGSVGElement>(null);
  const topics = new Map<string, number>();
  const levels = new Map([[0, t('memory.above')]]);
  const pinned = t('memory.pinned');
  const separator = t('memory.separator');
  let surface = 0;
  const labels: Point[] = [];
  for (const r of records) {
    topics.set(r.topic, (topics.get(r.topic) ?? 0) + 1);
    if (!levels.has(r.depth)) levels.set(r.depth, t('memory.depth', { level: r.depth }));
    if (!r.depth || r.pinned) surface++;
    if (r.label) labels.push(r);
  }
  const navigate = (e: KeyboardEvent<SVGElement>, i: number) => {
    const positions: Record<string, number> = {
      Home: 0, End: records.length - 1, ArrowRight: i + 1, ArrowDown: i + 1, ArrowLeft: i - 1, ArrowUp: i - 1,
    };
    const next = positions[e.key];
    if (next === undefined) return;
    e.preventDefault();
    const index = (next + records.length) % records.length;
    select(records[index]!.id);
    plot.current?.querySelectorAll<SVGGElement>('[role="radio"]')[index]?.focus();
  };
  return <div className="memory-water card">
    <div className="memory-plot">
      <div className="memory-below small"><span>{t('memory.surface', { count: surface })}</span>{t('memory.below', { count: records.length - surface })}</div>
      <svg ref={plot} width="100%" height="100%" role="radiogroup" aria-label={t('memory.chart')}>
        <g className="memory-waterline" aria-hidden="true" pointerEvents="none">
          <rect y="36.5%" width="100%" height="63.5%" fill="var(--dock)"/>
          <rect y="36.5%" width="100%" height="2" fill="var(--w2)"/>
        </g>
        {records.map((r, i) => {
          const active = item.id === r.id;
          const depth = r.pinned ? 0 : r.depth;
          const radius = active ? 8 : depth ? 5 : 6;
          const x = r.x + '%';
          const y = position(r);
          return <g key={r.id} role="radio" tabIndex={active ? 0 : -1} aria-checked={active}
            aria-label={[r.label, r.topic, r.text, levels.get(depth), r.pinned && pinned].filter(Boolean).join(separator)}
            onClick={() => select(r.id)} onKeyDown={e => navigate(e, i)}>
            <title>{r.text}</title>
            {/* Keep a 20px hit target without a second SVG element per record. */}
            <circle cx={x} cy={y} r={radius} stroke="transparent" strokeWidth={2 * (10 - radius)}
              fill={'var(--' + (depth ? 'w' + depth : 'sun') + ')'}/>
            {active && <circle className="memory-ring" cx={x} cy={y} r="14" fill="none" stroke="var(--sun)" strokeWidth="2"/>}
            {r.pinned && <circle cx={x} cy={y} r="3" fill="var(--panel)"/>}
          </g>;
        })}
        {labels.map(r => <text key={r.id} x={r.x + '%'} y={position(r)} dx={r.x > 85 ? -13 : 13} dy="5"
          textAnchor={r.x > 85 ? 'end' : 'start'} aria-hidden="true" data-current={r.id === item.id}
          onClick={() => select(r.id)}>{r.label}</text>)}
      </svg>
    </div>
    <div className="memory-topics small mute">{[...topics].map(([name, count]) => <span key={name}>{name} {formatNumber(count)}</span>)}</div>
  </div>;
});
