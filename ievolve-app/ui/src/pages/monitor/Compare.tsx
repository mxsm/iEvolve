import { useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { Button, CheckBars, Icon, Mark } from '../../components/ui';
import type { Candidate, Comparison } from '../../domain/monitor';
import { formatNumber, refusalText, useT } from '../../i18n';
import './compare.css';

function Measurement({ name, value, limit, unit }: {
  name: string; value: number; limit: number; unit: 'seconds' | 'GB';
}) {
  const t = useT();
  const format = (n: number) => unit === 'seconds' ? t('monitor.seconds', { value: n }) : formatNumber(n) + ' GB';
  const passed = value <= limit;
  return <div className="measurement">
    <span className="mute">{name}</span>
    <span className="actions"><Mark kind={passed ? 'ok' : 'bad'} label/>
      <b className={passed ? '' : 'c-bad'}>{format(value)}</b>
    </span>
    <meter min={0} max={limit * 1.5} value={value} aria-label={name}
      aria-valuetext={t('monitor.meter', { value: format(value), limit: format(limit) })} data-over={!passed}/>
  </div>;
}

function Option({ candidate, comparison, busy, choose }: {
  candidate: Candidate; comparison: Comparison; busy: boolean; choose: () => void;
}) {
  const t = useT();
  const { who, passed, total, extra } = candidate;
  const chosen = comparison.selected === who;
  return <article className="card candidate" data-chosen={chosen} aria-label={who}>
    <div className="actions">
      <h2 className="h2 grow">{who}</h2>
      <CheckBars passed={passed} running={0} total={total}/>
      <span className="small">{t('monitor.score', { passed, total })}</span>
    </div>
    <h3>{candidate.approach}</h3>
    <div className="measurements">
      <Measurement name={t('monitor.time')} value={candidate.seconds} unit="seconds" limit={comparison.limitSeconds}/>
      <Measurement name={t('monitor.memory')} value={candidate.memoryGb} unit="GB" limit={comparison.limitGb}/>
    </div>
    <p>{candidate.tradeoff}</p>
    {extra && <p className="actions small c-bad"><Mark kind="bad"/>{extra}</p>}
    <pre className="scroll" role="region" tabIndex={0} aria-label={t('monitor.keyChange', { who })}><code>{candidate.code}</code></pre>
    <p className="small mute">{candidate.changed} · {candidate.cost}</p>
    <Button variant={chosen ? 'primary' : 'plain'} disabled={busy || !!comparison.selected} onClick={choose}>
      {chosen && <Icon name="check" size={16}/>}{t(chosen ? 'monitor.selected' : 'monitor.select', { who })}
    </Button>
  </article>;
}

export function Compare() {
  const t = useT();
  const { snapshot, error } = useView('compare', {});
  const backend = useBackend();
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<Refused | { kind: 'stale' | 'failed' }>();
  if (!snapshot) return <main className="state-page" role="status">{error ?? t('common.loading')}</main>;
  const comparison = snapshot.data;
  async function choose(who: string) {
    setBusy(true);
    try {
      const result = await backend.act({ type: 'choose', who });
      setNotice(result.kind === 'done' ? undefined : result);
    } catch {
      setNotice({ kind: 'failed' });
    } finally { setBusy(false); }
  }
  return <main className="page scroll comparison">
    <div className="page-head">
      <h1>{comparison.name}</h1>
      <span>{t('monitor.limits', { seconds: comparison.limitSeconds, memory: comparison.limitGb })}</span>
    </div>
    <div role="status" className="actions">
      {comparison.selected ? <><Mark kind="ok"/>{t('monitor.settled', { who: comparison.selected })}</> :
        <><Mark kind="ask"/>{comparison.question}</>}
      {notice && <span className="c-bad">
        {notice.kind === 'refused' ? refusalText(t, notice.reason) : t(notice.kind === 'stale' ? 'monitor.resultsChanged' : 'monitor.selectFailed')}
      </span>}
    </div>
    <section aria-label={t('monitor.differences')} className="candidates">
      {comparison.candidates.map((candidate, index) => <Option key={index} candidate={candidate}
        comparison={comparison} busy={busy} choose={() => void choose(candidate.who)}/>)}
    </section>
    <section className="common-results">
      <h2 className="h2">{t('monitor.shared')}</h2>
      {comparison.same.map(text => <p key={text} className="actions"><Mark kind="ok"/>{text}</p>)}
    </section>
  </main>;
}
