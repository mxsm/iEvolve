import { useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import { Button, Icon, Mark } from '../../components/ui';
import type { Pack } from '../../domain/packs';
import './packs.css';

function score(pack: Pack) {
  const before = pack.trials.filter(([, pass]) => pass).length;
  const after = pack.trials.filter(([, , pass]) => pass).length;
  return { before, after, gain: after - before };
}

export function Packs({ scene }: { scene?: string }) {
  const backend = useBackend();
  const { snapshot, error } = useView('packs', { scene });
  const [index, select] = useState(0);
  const [notice, report] = useState('');
  const [busy, setBusy] = useState(false);
  if (!snapshot) return <main className="state-page" role="status">{error ?? '正在加载…'}</main>;
  const packs = snapshot.data;
  const pack = packs[index];
  if (!pack) return <main className="state-page"><Icon name="pack" size={32}/><h1 className="h2">还没有能力包</h1>
    <p>积累足够的任务记录后，可以在这里查看评估结果。</p></main>;
  const { before, after, gain } = score(pack);
  async function change(pack: Pack) {
    setBusy(true);
    try {
      const result = await backend.act({ type: 'pack', name: pack.name, enabled: !pack.enabled });
      report(result.kind === 'done' ? (pack.enabled ? '已停用，现有会话不受影响。' : '已启用，下次匹配时会带上。') :
        result.kind === 'refused' ? result.reason : '记录已变化，请重新查看');
    } finally { setBusy(false); }
  }
  return <main className="page scroll packs">
    <div className="page-head"><h1>能力包</h1><p>{packs.filter(p => p.enabled).length} 个在用，{packs.filter(p => score(p).gain <= 0).length} 个效果尚未证实</p></div>
    <div className="pack-grid">
      <section aria-label="能力包列表">
        {packs.map((entry, i) => <button className="pack-entry" key={entry.name} aria-pressed={i === index}
          onClick={() => { select(i); report(''); }}>
          <Icon name="pack"/><span className="grow">{entry.name}
            <span className="small mute">第 {entry.version} 版 · 用过 {entry.used} 次</span></span>
          {score(entry).gain <= 0 ? <span className="small c-sun">效果尚未证实</span> :
            <span className="actions small"><Mark kind={entry.enabled ? 'ok' : 'idle'}/>{entry.enabled ? '在用' : '已停用'}</span>}
        </button>)}
        <h2 className="h2">从哪些任务学到的</h2>
        {pack.sources.map(source => <p className="actions mute" key={source}><Icon name="clock" size={15}/>{source}</p>)}
      </section>
      <article>
        <h2 className="h2">{pack.name} <span className="mute small">第 {pack.version} 版</span></h2>
        <p>{pack.description}</p>
        <dl className="kv"><dt>什么时候</dt><dd>{pack.when}</dd><dt>范围</dt><dd>{pack.limits}</dd></dl>
        <section className="card pack-trials">
          <div className="actions"><b className="grow h2">用同一批任务复测</b><span className="mute small">平均多用 {pack.overhead} 秒</span></div>
          <div className="actions pack-score"><b>{before} / {pack.trials.length}</b><Icon name="arrow"/><b>{after} / {pack.trials.length}</b>
            {gain > 0 ? <span className="c-ok">多通过 {gain} 项</span> : <span className="c-sun">效果尚未证实</span>}</div>
          <table className="table">
            <thead><tr><th>复测任务</th><th>不用时</th><th>用上后</th></tr></thead>
            <tbody>{pack.trials.map(([name, a, b]) => <tr key={name}><th scope="row">{name}</th>
              {[a, b].map((pass, i) => <td key={i}><span className="actions"><Mark kind={pass ? 'ok' : 'bad'}/>{pass ? '通过' : '没通过'}</span></td>)}
            </tr>)}</tbody>
          </table>
        </section>
        <p className="mute small">{pack.enabled ? '停用后，新任务不再带上这个能力包。' : '启用后，符合条件的新任务会自动带上这个能力包。'}现有会话不受影响。</p>
        <div className="actions"><Button disabled={busy} onClick={() => change(pack)}>{pack.enabled ? '停用能力包' : '启用能力包'}</Button>
          <span role="status">{notice}</span></div>
      </article>
    </div>
  </main>;
}
