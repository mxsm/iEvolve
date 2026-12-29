import { formatNumber } from '../../i18n';

export function FileStat({ add, del }: { add: number; del: number }) {
  return <span className="stat">
    {add > 0 && <span className="c-ok">+{formatNumber(add)}</span>}
    {del > 0 && <span className="c-bad">−{formatNumber(del)}</span>}
  </span>;
}
