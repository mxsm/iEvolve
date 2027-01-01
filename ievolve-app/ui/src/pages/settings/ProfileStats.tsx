import { useRef, useState } from 'react';
import type { Profile } from '../../app/profile';
import { Icon } from '../../components/ui';
import { formatNumber, useT } from '../../i18n';

export type ActivityRecord = { when?: string; used?: string; durationMs?: number };

const day = 86400000;
function localDay(date: Date) {
  return Date.UTC(date.getFullYear(),date.getMonth(),date.getDate());
}

export function activityStats(records: ActivityRecord[], days: number, now = new Date()) {
  const byDate = new Map<number,number>();
  const today = localDay(now);
  let hasUsage = false, total = 0, longest = 0, peak = 0;
  for (const row of records) {
    const measured = row.used && /^\d+$/.test(row.used) ? Number(row.used) : NaN;
    const count = Number.isSafeInteger(measured) ? measured : undefined;
    if (count !== undefined) {
      total += count;
      hasUsage = true;
    }
    if (row.durationMs && Number.isFinite(row.durationMs)) longest = Math.max(longest,row.durationMs);
    if (!row.when) continue;
    const date = localDay(new Date(row.when));
    if (!Number.isFinite(date) || date > today) continue;
    const next = (byDate.get(date) ?? 0) + (count ?? 0);
    byDate.set(date,next);
    peak = Math.max(peak,next);
  }
  let previous = 0, streak = 0, best = 0;
  for (const date of Array.from(byDate.keys()).sort((a,b) => a - b)) {
    streak = date - previous === day ? streak + 1 : 1;
    best = Math.max(streak,best);
    previous = date;
  }
  const series = Array.from({length:days},(_,i) => {
    const date = today - (days - 1 - i) * day;
    return {date, count:byDate.get(date)};
  });
  return { series, total:hasUsage ? total : undefined, peak:peak || undefined, best:best || undefined, longest:longest || undefined };
}

export function ProfileStats({ records, profile }: {records:ActivityRecord[]; profile:Profile}) {
  const t = useT();
  const [range, change] = useState(30);
  const [notice, report] = useState('');
  const card = useRef<HTMLDivElement>(null);
  const {series, total, peak, best, longest} = activityStats(records,range);
  const max = Math.max(1,...series.map(row => row.count ?? 0));
  const number = (value?:number) => value === undefined ? '—' : formatNumber(value);
  const stats = [[t('nav.sessionsCount'),number(records.length)], [t('nav.tokensTotal'),number(total)],
    [t('nav.peakTokens'),number(peak)], [t('nav.activityStreak'),number(best)],
    [t('nav.longestTask'),longest ? formatNumber(Math.ceil(longest/1000))+' s' : '—']] as const;
  async function save(copy: boolean) {
    if (!card.current) return;
    const canvas = document.createElement('canvas');
    canvas.width = 1320;
    canvas.height = 620;
    const ctx = canvas.getContext('2d')!;
    const styles = getComputedStyle(card.current);
    function fill(token:string) { ctx.fillStyle = styles.getPropertyValue(token).trim(); }
    fill('--desk-side');
    ctx.fillRect(0,0,1320,620);
    fill('--ws-text');
    ctx.font = '600 42px "Segoe UI", sans-serif';
    ctx.fillText(profile.name,60,90,830);
    ctx.fillText('iEvolve',1100,90,170);
    ctx.font = '26px "Segoe UI", sans-serif';
    fill('--desk-sub');
    ctx.fillText(profile.username ? '@'+profile.username : t('nav.account'),60,136,990);
    stats.forEach(([label,value],i) => {
      const x = 60 + i*245;
      ctx.font = '25px "Segoe UI", sans-serif';
      fill('--desk-sub');
      ctx.fillText(label,x,231,224);
      ctx.font = '600 36px "Segoe UI", sans-serif';
      fill('--ws-text');
      ctx.fillText(value,x,285,222);
    });
    const width = 1200/range;
    series.forEach(({count},i) => {
      const height = Math.max(6,Math.round((count ?? 0)*146/max));
      fill(count ? '--ws-blue':'--desk-input-edge');
      ctx.fillRect(60 + width*i,505-height,width*.76,height);
    });
    fill('--desk-sub');
    ctx.font = '24px "Segoe UI", sans-serif';
    ctx.fillText(t('nav.tokenActivity')+' · '+t('nav.profileRange',{count:range})+' · '+t('nav.profile.device'),60,565,1200);
    try {
      const blob = await new Promise<Blob>((resolve,reject) => canvas.toBlob(value => value ? resolve(value) : reject()));
      if (copy) {
        await navigator.clipboard.write([new ClipboardItem({'image/png':blob})]);
        report(t('nav.copiedText'));
      } else {
        const link = document.createElement('a');
        link.href = URL.createObjectURL(blob);
        link.download = 'iEvolve-profile.png';
        link.click();
        setTimeout(() => URL.revokeObjectURL(link.href), 30000);
      }
    } catch { report(t('common.failed')); }
  }
  return <section className="profile-stats">
    <header><h2>{t('nav.activityTitle')}</h2>
      <div className="look-actions">
        {notice && <output>{notice}</output>}
        <button type="button" title={t('nav.copyCard')} aria-label={t('nav.copyCard')} onClick={() => void save(true)}><Icon name="copy" size={15}/></button>
        <button type="button" onClick={() => void save(false)}><Icon name="down" size={15}/>{t('nav.saveCard')}</button>
      </div>
    </header>
    <div className="stats-body" ref={card}>
      <dl>{stats.map(([title,value]) => <div key={title}><dt>{title}</dt><dd>{value}</dd></div>)}</dl>
      <header><h3>{t('nav.tokenActivity')}</h3>
        <div className="range-buttons">
          {[7,30,90].map(days => <button type="button" key={days} aria-pressed={days===range} onClick={() => change(days)}>
            {t('nav.profileRange',{count:days})}</button>)}
        </div>
      </header>
      <div className="token-chart" role="img" aria-label={t('nav.tokenActivity')+' · '+t('nav.profileRange',{count:range})}>
        {series.map(({date,count}) => <i key={date} data-used={!!count || undefined}
          title={new Date(date).toISOString().slice(0,10)+' · '+number(count)} style={{height:Math.max(4,100*(count ?? 0)/max)+'%'}}/>)}
        {!series.some(r => r.count) && <span>{t('nav.noActivity')}</span>}
      </div>
    </div>
    <p className="small mute">{t('nav.activityScope')}</p>
  </section>;
}
