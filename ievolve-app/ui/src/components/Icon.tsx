/** Line icons on a 24 by 24 grid. */
const ICONS = {
  close: 'M6 6l12 12M18 6L6 18',
  max: 'M6 6h12v12H6z',
  min: 'M5 12h14',
  restore: 'M5 9h10v10H5zM9 9V5h10v10h-4',
};

export function Icon({ name, size = 18 }: { name: keyof typeof ICONS; size?: number }) {
  return (
    <svg className="icon" width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.7} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={ICONS[name]} />
    </svg>
  );
}
