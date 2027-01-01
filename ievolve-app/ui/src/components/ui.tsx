import { createElement, memo, useEffect, useId, useRef, useState, type ButtonHTMLAttributes, type ReactNode } from 'react';
import atomLarge from '../assets/atom.webp';
import atomSmall from '../assets/atom-small.webp';
import { formatNumber, useT } from '../i18n';
import { ICONS, type IconName } from './icon-paths';

export const Icon = memo(function Icon({ name, size = 18, width = 1.7 }: { name: IconName; size?: number; width?: number }) {
  return (
    <svg className="icon" width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={width} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={ICONS[name]} />
    </svg>
  );
});

// The browser mirrors the selected option inside this inert button.
export function SelectValue() {
  if (!('HTMLSelectedContentElement' in window)) return null;
  return <button type="button">{createElement('selectedcontent', { className: 'clip' })}</button>;
}

/** One set of shapes for steps, trails and checks, so status never depends on color alone. */
export type MarkKind = 'you' | 'mem' | 'write' | 'ok' | 'bad' | 'now' | 'ask' | 'idle';
const MARK_LABEL = {
  you: 'common.statusYou', mem: 'common.statusMemory', write: 'common.statusWrite', ok: 'common.statusPassed',
  bad: 'common.statusBad', now: 'common.statusNow', ask: 'common.statusAsk', idle: 'common.statusIdle',
} as const satisfies Record<MarkKind, string>;

const ring = (color: string) => <circle cx="8" cy="8" r="6.3" fill="var(--bg)" stroke={color} strokeWidth="1.6" />;
const MARK_SHAPES = {
  you: <circle cx="8" cy="8" r="4.6" fill="var(--ink)" />,
  mem: <path d="M8 1.6L14 8l-6 6.4L2 8z" fill="var(--gold)" />,
  write: <rect x="3" y="3" width="10" height="10" rx="2.4" fill="var(--bg)" stroke="var(--mute)" strokeWidth="1.7" />,
  ok: <>{ring('var(--ok)')}<path d="M5.2 8.2l2 2 3.6-4" fill="none" stroke="var(--ok)" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" /></>,
  bad: <>{ring('var(--bad)')}<path d="M6 6l4 4M10 6l-4 4" fill="none" stroke="var(--bad)" strokeWidth="1.6" strokeLinecap="round" /></>,
  now: <><circle cx="8" cy="8" r="6" fill="none" stroke="var(--line2)" strokeWidth="1.8" /><path d="M8 2a6 6 0 1 0 6 6" fill="none" stroke="var(--run)" strokeWidth="2" strokeLinecap="round" /></>,
  ask: <>{ring('var(--sun)')}<path d="M8 4.9v3.6M8 11v.1" fill="none" stroke="var(--sun)" strokeWidth="1.8" strokeLinecap="round" /></>,
  idle: <circle cx="8" cy="8" r="6.2" fill="none" stroke="var(--line2)" strokeWidth="1.6" />,
} as const satisfies Record<MarkKind, ReactNode>;

export function Mark({ kind, size = 16, label }: { kind: MarkKind; size?: number; label?: boolean }) {
  const t = useT();
  return (
    <svg className="mark" data-kind={kind} width={size} height={size} viewBox="0 0 16 16" {...(label ? { role: 'img', 'aria-label': t(MARK_LABEL[kind]) } : { 'aria-hidden': true })}>
      {MARK_SHAPES[kind]}
    </svg>
  );
}

export function Atom({ size }: { size: number }) {
  return <img className="atom" src={size > 70 ? atomLarge : atomSmall} alt="" width={size} height={size} draggable={false} />;
}

export function Logo() {
  return (
    <span className="logo">
      <Atom size={30} />
      iEvolve
    </span>
  );
}

type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & { variant?: 'primary' | 'plain' | 'danger'; size?: 's' | 'm' | 'l' };
export function Button({ variant = 'plain', size, className = '', ...rest }: ButtonProps) {
  return <button type="button" className={['btn', variant !== 'plain' && variant, size, className].filter(Boolean).join(' ')} {...rest} />;
}

export function IconButton({ icon, label, size = 18, small, ...rest }: { icon: IconName; label: string; size?: number; small?: boolean } & ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button type="button" className={small ? 'icon-btn s' : 'icon-btn'} aria-label={label} title={label} {...rest}>
      <Icon name={icon} size={size} />
    </button>
  );
}

export function Segmented<T extends string | number>({ label, value, options, onChange }: { label: string; value: T; options: ReadonlyArray<readonly [T, string]>; onChange: (value: T) => void }) {
  return (
    <div className="segmented" role="group" aria-label={label}>
      {options.map(([key, name]) => (
        <button key={key} type="button" aria-pressed={key === value} onClick={() => onChange(key)}>{name}</button>
      ))}
    </div>
  );
}

export function Switch({ label, on, onChange }: { label: string; on: boolean; onChange: (on: boolean) => void }) {
  return (
    <button type="button" role="switch" className="switch" aria-checked={on} aria-label={label} onClick={() => onChange(!on)}>
      <span />
    </button>
  );
}

/** Radio group with arrow key support. */
export function Options<T extends string | number>({ label, value, options, onChange, className = 'options' }: { label: string; value: T; options: ReadonlyArray<{ key: T; title: ReactNode; note?: ReactNode; end?: ReactNode }>; onChange: (value: T) => void; className?: string }) {
  const box = useRef<HTMLDivElement>(null);
  const move = (step: number) => {
    const at = options.findIndex((o) => o.key === value);
    const next = (at + step + options.length) % options.length;
    onChange(options[next]!.key);
    box.current?.querySelectorAll<HTMLButtonElement>('[role=radio]')[next]?.focus();
  };
  return (
    <div ref={box} className={className} role="radiogroup" aria-label={label}
      onKeyDown={(e) => {
        if (e.key === 'ArrowDown' || e.key === 'ArrowRight') { e.preventDefault(); move(1); }
        if (e.key === 'ArrowUp' || e.key === 'ArrowLeft') { e.preventDefault(); move(-1); }
      }}>
      {options.map((o) => (
        <button key={o.key} type="button" role="radio" className="option" aria-checked={o.key === value} tabIndex={o.key === value ? 0 : -1} onClick={() => onChange(o.key)}>
          <span className="radio" />
          <span className="grow"><b>{o.title}</b>{o.note && <span className="small mute">{o.note}</span>}</span>
          {o.end}
        </button>
      ))}
    </div>
  );
}

/** Button that opens a menu. Closes on Escape, on a click outside, and after a choice. */
export function Menu({ trigger, label, disabled, inline, placement = 'up', align = 'left', className = 'tool-btn', children }: { trigger: ReactNode; label: string; disabled?: boolean; inline?: boolean; placement?: 'up' | 'down'; align?: 'left' | 'right'; className?: string; children: (close: () => void) => ReactNode }) {
  const [open, setOpen] = useState(false);
  const Box = inline ? 'span' : 'div';
  const wrap = useRef<HTMLDivElement>(null);
  const id = useId();
  const close = () => { setOpen(false); wrap.current?.querySelector('button')?.focus(); };
  useEffect(() => {
    if (!open) return;
    const outside = (e: PointerEvent) => { if (!wrap.current?.contains(e.target as Node)) setOpen(false); };
    document.addEventListener('pointerdown', outside);
    wrap.current?.querySelector<HTMLElement>('[role^=menuitem]:not(:disabled)')?.focus();
    return () => document.removeEventListener('pointerdown', outside);
  }, [open]);
  return (
    <Box className="menu-wrap" ref={wrap} onBlur={(e) => { if (!e.currentTarget.contains(e.relatedTarget)) setOpen(false); }}
      onKeyDown={(e) => {
        if (!open) return;
        if (e.key === 'Escape') { e.stopPropagation(); close(); return; }
        if (!['ArrowDown','ArrowUp','Home','End'].includes(e.key)) return;
        e.preventDefault();
        const items = [...wrap.current!.querySelectorAll<HTMLElement>('[role^=menuitem]:not(:disabled)')];
        const at = items.indexOf(document.activeElement as HTMLElement);
        const index = e.key === 'Home' ? 0 : e.key === 'End' ? items.length - 1 :
          (at + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length;
        items[index]?.focus();
      }}>
      <button type="button" className={className} disabled={disabled} aria-haspopup="menu" aria-expanded={open} aria-controls={open ? id : undefined} aria-label={label} title={label} onClick={() => setOpen(!open)}>{trigger}</button>
      {open && <Box id={id} role="menu" aria-label={label} className={`menu ${placement} ${align}`}>{children(close)}</Box>}
    </Box>
  );
}

export function ChoiceMenu<T extends string>({ label, value, options, onChange, foot, showValue, ...rest }: { label: string; value: T; options: ReadonlyArray<{ key: T; name: string; note?: string }>; onChange: (value: T) => void; foot?: string; showValue?: ReactNode; inline?: boolean; placement?: 'up' | 'down'; align?: 'left' | 'right'; className?: string }) {
  return (
    <Menu label={label} trigger={<>{showValue ?? options.find((o) => o.key === value)?.name}{!rest.inline && <Icon name="down" size={13} />}</>} {...rest}>
      {(close) => (
        <>
          {options.map((o) => (
            <button key={o.key} type="button" role="menuitemradio" aria-checked={o.key === value} onClick={() => { onChange(o.key); close(); }}>
              <span className="grow"><b style={{ display: 'block', fontWeight: 500 }}>{o.name}</b>{o.note && <span className="small mute">{o.note}</span>}</span>
              {o.key === value && <span className="c-sun"><Icon name="check" size={16} width={2} /></span>}
            </button>
          ))}
          {foot && <p className="foot">{foot}</p>}
        </>
      )}
    </Menu>
  );
}

/** Small cells in the title bar: passed, being checked, not checked yet. */
export function CheckBars({ passed, running, total }: { passed: number; running: number; total: number }) {
  const t = useT();
  const label = t('common.checks', {
    count: total, passed: formatNumber(passed), running: formatNumber(running), total: formatNumber(total),
  });
  return (
    <span role="img" aria-label={label} className="bars">
      {Array.from({ length: total }, (_, i) => (
        <span key={i} className={i < passed ? 'passed' : i < passed + running ? 'checking' : undefined} />
      ))}
    </span>
  );
}
