import { useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { Atom, Button, CheckBars, Icon, Mark } from '../../components/ui';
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
    <span className="metric-value"><Mark kind={passed ? 'ok' : 'bad'} label/>
      <b className={passed ? '' : 'c-bad'}>{format(value)}</b>
    </span>
    <span className="metric-track">
      <meter min={0} max={limit * 1.5} value={value} aria-label={name}
        aria-valuetext={t('monitor.meter', { value: format(value), limit: format(limit) })} data-over={!passed}/>
    </span>
  </div>;
}

function Option({ candidate, comparison, busy, choose }: {
  candidate: Candidate; comparison: Comparison; busy: boolean; choose: () => void;
}) {
  const t = useT();
  const { who, passed, total, extra } = candidate;
  const chosen = comparison.selected === who;
  return <article className="card candidate benchmark" data-chosen={chosen} aria-label={who}>
    <header className="candidate-head">
      <h2 className="h2">
        {who === t('home.native') ? <Atom size={23}/> : <Icon name={who === 'Codex' ? 'codex' : 'terminal'} size={21}/>}
        {who}
      </h2>
      <span className="candidate-score small">
        <CheckBars passed={passed} running={0} total={total}/>
        {t('monitor.score', { passed, total })}
      </span>
    </header>
    <h3>{candidate.approach}</h3>
    <div className="measurements">
      <Measurement name={t('monitor.time')} value={candidate.seconds} unit="seconds" limit={comparison.limitSeconds}/>
      <Measurement name={t('monitor.memory')} value={candidate.memoryGb} unit="GB" limit={comparison.limitGb}/>
    </div>
    <div className="tradeoff">
      <p>{candidate.tradeoff}</p>
      {extra && <p className="small c-bad"><Mark kind="bad"/>{extra}</p>}
    </div>
    <pre className="scroll" role="region" tabIndex={0} aria-label={t('monitor.keyChange', { who })}><code>{candidate.code}</code></pre>
    <p className="candidate-cost small mute">{candidate.changed} · {candidate.cost}</p>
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
    <header className="page-head">
      <h1>{comparison.name}</h1>
      <span className="comparison-limits"><Icon name="sliders" size={16}/>
        {t('monitor.limits', { seconds: comparison.limitSeconds, memory: comparison.limitGb })}
      </span>
    </header>
    <div role="status" className="comparison-status">
      {comparison.selected ? <p><Mark kind="ok" size={18}/>{t('monitor.settled', { who: comparison.selected })}</p> :
        <p><Mark kind="ask" size={18}/>{comparison.question}</p>}
      {notice && <p className="c-bad"><Mark kind="bad"/>
        {notice.kind === 'refused' ? refusalText(t, notice.reason) : t(notice.kind === 'stale' ? 'monitor.resultsChanged' : 'monitor.selectFailed')}
      </p>}
    </div>
    <section aria-label={t('monitor.differences')} className="candidates">
      {comparison.candidates.map((candidate, index) => <Option key={index} candidate={candidate}
        comparison={comparison} busy={busy} choose={() => void choose(candidate.who)}/>)}
    </section>
    <section className="common-results comparison-shared">
      <h2 className="h2">{t('monitor.shared')}</h2>
      {comparison.same.map(text => <p key={text} className="actions"><Mark kind="ok"/>{text}</p>)}
    </section>
  </main>;
}
