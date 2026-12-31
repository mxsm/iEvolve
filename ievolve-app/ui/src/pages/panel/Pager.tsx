import { Button } from '../../components/ui';
import { useT } from '../../i18n';

export const pageSize = 100;

export function Pager({ offset, total, move }: { offset: number; total: number; move: (offset: number) => void }) {
  const t = useT();
  if (total <= pageSize) return null;
  return <div className="panel-line small">
    <Button size="s" disabled={!offset} onClick={() => move(offset - pageSize)}>{t('panel.previous')}</Button>
    <span className="grow mute" role="status">{t('panel.range', { start: offset + 1, end: Math.min(offset + pageSize, total), total })}</span>
    <Button size="s" disabled={offset + pageSize >= total} onClick={() => move(offset + pageSize)}>{t('panel.next')}</Button>
  </div>;
}
