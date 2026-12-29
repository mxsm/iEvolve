import { useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { Button, Icon, Mark } from '../../components/ui';
import type { Pack } from '../../domain/packs';
import { formatNumber, refusalText, useT } from '../../i18n';
import './packs.css';

function score(pack: Pack) {
  const before = pack.trials.filter(([, pass]) => pass).length;
  const after = pack.trials.filter(([, , pass]) => pass).length;
  return { before, after, gain: after - before };
}

export function Packs({ scene }: { scene?: string }) {
  const t = useT();
  const backend = useBackend();
  const { snapshot, error } = useView('packs', { scene });
  const [index, select] = useState(0);
  const [notice, report] = useState<'packs.enabled' | 'packs.disabled' | 'packs.stale' | 'packs.failed' | Refused>();
  const [busy, setBusy] = useState(false);
  if (!snapshot) return <main className="state-page" role="status">{error ?? t('common.loading')}</main>;
  const packs = snapshot.data;
  const pack = packs[index];
  if (!pack) return <main className="state-page"><Icon name="pack" size={32}/><h1 className="h2">{t('packs.empty')}</h1>
    <p>{t('packs.emptyHint')}</p></main>;
  const scores = packs.map(score);
  const { before, after, gain } = scores[index]!;
  const total = formatNumber(pack.trials.length);
  async function change(pack: Pack) {
    setBusy(true);
    try {
      const result = await backend.act({ type: 'pack', name: pack.id, enabled: !pack.enabled });
      report(result.kind === 'done' ? (pack.enabled ? 'packs.disabled' : 'packs.enabled') :
        result.kind === 'refused' ? result : 'packs.stale');
    } catch {
      report('packs.failed');
    } finally { setBusy(false); }
  }
  return <main className="page scroll packs">
    <div className="page-head"><h1>{t('nav.packs')}</h1><p>{t('packs.summary', {
      enabled: packs.filter(p => p.enabled).length, unproven: scores.filter(s => s.gain <= 0).length,
    })}</p></div>
    <div className="pack-grid">
      <section aria-label={t('packs.list')}>
        {packs.map((entry, i) => <button className="pack-entry" key={entry.id} aria-pressed={i === index}
          onClick={() => { select(i); report(undefined); }}>
          <Icon name="pack"/><span className="grow">{entry.name}
            <span className="small mute">{t('packs.usage', { version: entry.version, count: entry.used })}</span></span>
          {scores[i]!.gain <= 0 ? <span className="small c-sun">{t('packs.unproven')}</span> :
            <span className="actions small"><Mark kind={entry.enabled ? 'ok' : 'idle'}/>{t(entry.enabled ? 'packs.active' : 'packs.inactive')}</span>}
        </button>)}
        <h2 className="h2">{t('packs.sources')}</h2>
        {pack.sources.map(source => <p className="actions mute" key={source}><Icon name="clock" size={15}/>{source}</p>)}
      </section>
      <article>
        <h2 className="h2">{pack.name} <span className="mute small">{t('packs.version', { version: pack.version })}</span></h2>
        <p>{pack.description}</p>
        <dl className="kv"><dt>{t('packs.when')}</dt><dd>{pack.when}</dd><dt>{t('packs.scope')}</dt><dd>{pack.limits}</dd></dl>
        <section className="card pack-trials">
          <div className="actions"><b className="grow h2">{t('packs.trials')}</b><span className="mute small">{t('packs.overhead', { count: pack.overhead })}</span></div>
          <div className="actions pack-score">
            <b>{formatNumber(before)} / {total}
              {!!pack.trials.length && <meter aria-label={t('packs.before')} value={before} max={pack.trials.length}/>}
            </b>
            <Icon name="arrow"/>
            <b>{formatNumber(after)} / {total}
              {!!pack.trials.length && <meter aria-label={t('packs.after')} value={after} max={pack.trials.length}/>}
            </b>
            {gain > 0 ? <span className="c-ok">{t('packs.gain', { count: gain })}</span> : <span className="c-sun">{t('packs.unproven')}</span>}</div>
          <table className="table">
            <thead><tr><th>{t('packs.task')}</th><th>{t('packs.before')}</th><th>{t('packs.after')}</th></tr></thead>
            <tbody>{pack.trials.map(([name, a, b]) => <tr key={name}><th scope="row">{name}</th>
              {[a, b].map((pass, i) => <td key={i}><span className="actions"><Mark kind={pass ? 'ok' : 'bad'}/>{t(pass ? 'common.statusPassed' : 'common.statusBad')}</span></td>)}
            </tr>)}</tbody>
          </table>
        </section>
        <p className="mute small">{t(pack.enabled ? 'packs.disableEffect' : 'packs.enableEffect')}</p>
        <div className="actions"><Button disabled={busy} onClick={() => change(pack)}>{t(pack.enabled ? 'packs.disable' : 'packs.enable')}</Button>
          <span role="status">{typeof notice === 'string' ? t(notice) : notice && refusalText(t, notice.reason)}</span></div>
      </article>
    </div>
  </main>;
}
