import { useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import { Button, CheckBars, Icon, Mark } from '../../components/ui';
import type { Candidate, Comparison } from '../../domain/monitor';
import './compare.css';

function Measurement({ name, value, limit, unit }: {
  name: string; value: number; limit: number; unit: string;
}) {
  const passed = value <= limit;
  return <div className="measurement">
    <span className="mute">{name}</span>
    <span className="actions"><Mark kind={passed ? 'ok' : 'bad'} label/>
      <b className={passed ? '' : 'c-bad'}>{value} {unit}</b>
    </span>
    <meter min={0} max={limit * 1.5} value={value} aria-label={name}
      aria-valuetext={`${value} ${unit}，上限 ${limit} ${unit}`} data-over={!passed}/>
  </div>;
}

function Option({ candidate, comparison, busy, choose }: {
  candidate: Candidate; comparison: Comparison; busy: boolean; choose: () => void;
}) {
  const { who, passed, total, extra } = candidate;
  const chosen = comparison.selected === who;
  return <article className="card candidate" data-chosen={chosen} aria-label={who}>
    <div className="actions">
      <h2 className="h2 grow">{who}</h2>
      <CheckBars passed={passed} running={0} total={total}/>
      <span className="small">{passed} / {total} 通过</span>
    </div>
    <h3>{candidate.approach}</h3>
    <div className="measurements">
      <Measurement name="耗时" value={candidate.seconds} unit="秒" limit={comparison.limitSeconds}/>
      <Measurement name="峰值内存" value={candidate.memoryGb} unit="GB" limit={comparison.limitGb}/>
    </div>
    <p>{candidate.tradeoff}</p>
    {extra && <p className="actions small c-bad"><Mark kind="bad"/>{extra}</p>}
    <pre className="scroll" role="region" tabIndex={0} aria-label={who + ' 的关键改动'}><code>{candidate.code}</code></pre>
    <p className="small mute">{candidate.changed} · {candidate.cost}</p>
    <Button variant={chosen ? 'primary' : 'plain'} disabled={busy || !!comparison.selected} onClick={choose}>
      {chosen && <Icon name="check" size={16}/>}{chosen ? '已选 ' : '选用 '}{who}
    </Button>
  </article>;
}

export function Compare() {
  const { snapshot, error } = useView('compare', {});
  const backend = useBackend();
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState('');
  if (!snapshot) return <main className="state-page" role="status">{error ?? '正在加载…'}</main>;
  const comparison = snapshot.data;
  async function choose(who: string) {
    setBusy(true);
    try {
      const result = await backend.act({ type: 'choose', who });
      setNotice(result.kind === 'refused' ? result.reason : result.kind === 'stale' ? '结果已变化，请重新查看' : '');
    } catch {
      setNotice('选择失败，请重试');
    } finally { setBusy(false); }
  }
  return <main className="page scroll comparison">
    <div className="page-head">
      <h1>{comparison.name}</h1>
      <span>耗时不超过 {comparison.limitSeconds} 秒，峰值内存不超过 {comparison.limitGb} GB</span>
    </div>
    <div role="status" className="actions">
      {comparison.selected ? <><Mark kind="ok"/>已选用 {comparison.selected} 的结果，任务已移出待决定列表。</> :
        <><Mark kind="ask"/>{comparison.question}</>}
      {notice && <span className="c-bad">{notice}</span>}
    </div>
    <section aria-label="结果差异" className="candidates">
      {comparison.candidates.map(candidate => <Option key={candidate.who} candidate={candidate}
        comparison={comparison} busy={busy} choose={() => void choose(candidate.who)}/>)}
    </section>
    <section className="common-results">
      <h2 className="h2">相同的地方</h2>
      {comparison.same.map(text => <p key={text} className="actions"><Mark kind="ok"/>{text}</p>)}
    </section>
  </main>;
}
