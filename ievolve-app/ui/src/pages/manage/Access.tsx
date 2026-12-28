import { useState } from 'react';
import { href } from '../../app/routes';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { Button, Icon, Mark } from '../../components/ui';
import type { AccessAction, Connection } from '../../domain/access';
import { refusalText, useT } from '../../i18n';
import './access.css';

const policies = ['local', 'listed', 'any'] as const;

function Flow({ row, selected, pick, local }: { row: Connection; selected: boolean; pick: () => void; local: boolean }) {
  const t = useT();
  const { agent, destination, host, count, status } = row;
  const open = status === 'granted' || status === 'revoked';
  const text = status === 'pending' ? t('access.pending') : t(status === 'blocked' ? 'access.blockedCount' : 'access.attempts', { count });
  const statusText = t(open && local ? 'access.disabled' : `access.${status}`);
  const showState = open && (local || status === 'revoked');
  return <button className="access-flow" data-state={status} onClick={pick} aria-expanded={selected}>
    <span className="access-source">{agent}</span>
    <span className="access-wire">
      <svg viewBox="0 0 100 20" preserveAspectRatio="none" aria-hidden="true">
        <path d={open ? 'M0 10H100' : 'M0 10H70'} stroke="currentColor" strokeWidth={Math.max(2, Math.sqrt(count) / 4)}
          strokeDasharray={status === 'pending' ? '4 3' : undefined} vectorEffect="non-scaling-stroke"/>
      </svg>
      {!open && <Mark kind={status === 'blocked' ? 'bad' : 'ask'} size={18}/>}
    </span>
    <span className="access-destination">
      <span>{destination}</span><code className="mute">{host}</code>
      {showState && <span className="small mute">{statusText}</span>}
    </span>
    <span>{text}</span>
    {!showState && status !== 'pending' && <span className="sr">{statusText}</span>}
  </button>;
}

type Confirmation = { action: Extract<AccessAction, { op: 'policy' | 'permit' }> };

function ConfirmationText({ action, connections }: Confirmation & { connections: Connection[] }) {
  const t = useT();
  const row = action.op === 'permit' ? connections.find(c =>
    (c.agentId ?? c.agent) === action.agent && c.host === action.host) : undefined;
  const effect = action.op === 'policy' ? t('access.changeEffect', {
    policy: t(`access.${action.policy}`), effect: t(`access.${action.policy}Effect`),
  }) : t(action.allow ? 'access.allowEffect' : 'access.revokeEffect', {
    agent: row?.agent ?? action.agent, host: action.host, payload: row?.payload,
  });
  return <p className="grow" role="status">{effect} {t('access.sample')}</p>;
}

export function Access({ scene }: { scene?: string }) {
  const t = useT();
  const backend = useBackend();
  const { snapshot, error } = useView('access', { scene });
  const [expanded, expand] = useState('');
  const [confirmation, ask] = useState<Confirmation>();
  const [notice, report] = useState<'access.updated' | 'access.stale' | 'access.failed' | Refused>();
  const [busy, setBusy] = useState(false);
  if (!snapshot) return <main className="state-page" role="status">{error ?? t('common.loading')}</main>;
  const { connections, policy, rules } = snapshot.data;
  if (!connections.length) return <main className="state-page"><Icon name="shield" size={30}/><h1 className="h2">{t('access.empty')}</h1><p>{t('access.emptyHint')}</p></main>;
  const vendors = connections.filter(c => c.vendor && c.status === 'granted').length;
  const local = policy === 'local';
  async function confirm() {
    if (!confirmation || busy) return;
    setBusy(true);
    try {
      const result = await backend.act(confirmation.action);
      report(result.kind === 'done' ? 'access.updated' : result.kind === 'refused' ? result : 'access.stale');
    } catch {
      report('access.failed');
    } finally {
      setBusy(false);
      ask(undefined);
    }
  }
  function prompt(value: Confirmation) {
    report(undefined);
    ask(value);
  }
  function permit({ agentId, agent, host, status }: Connection) {
    prompt({ action: { type: 'access', op: 'permit', agent: agentId ?? agent, host, allow: status === 'revoked' } });
  }
  return <main className="page scroll access-page">
    <header className="page-head">
      <h1>{local || (policy === 'listed' && !vendors) ? t('access.localTitle') :
        policy === 'any' ? t('access.anyTitle') : t('access.vendors', { count: vendors })}</h1>
      <p>{t('access.native')}</p>
    </header>
    <div className="access-policies" role="group" aria-label={t('access.policy')}>
      {policies.map(key =>
        <button key={key} aria-pressed={policy === key} onClick={() => {
          if (key === policy) { ask(undefined); return; }
          prompt({ action: { type: 'access', op: 'policy', policy: key } });
        }}>
          <b>{t(`access.${key}`)}</b><span className="small mute">{t(`access.${key}Effect`)}</span>
        </button>)}
    </div>
    {confirmation && <div className="card gold access-confirm" role="group" aria-label={t('access.confirmation')}>
      <ConfirmationText {...confirmation} connections={connections}/>
      <Button size="s" disabled={busy} onClick={() => ask(undefined)}>{t('memory.cancel')}</Button>
      <Button size="s" disabled={busy} variant="primary" onClick={confirm}>
        {t(confirmation.action.op === 'policy' ? 'access.confirmChange' :
          confirmation.action.allow ? 'access.confirmAllow' : 'access.confirmRevoke')}
      </Button>
    </div>}
    {notice && <p role="status" className="small mute">{typeof notice === 'string' ? t(notice) : refusalText(t, notice.reason)}</p>}
    <figure className="access-map card" aria-label={t('access.map')}>
      <div className="access-axis small mute"><span>{t('access.device')}</span><span>{t('access.outside')}</span><span>{t('access.week')}</span></div>
      {connections.map(row => {
        const { agent, host, status, session, payload, blocked } = row;
        const key = (row.agentId ?? agent) + (blocked ? 'blocked' : host);
        const selected = expanded === key;
        const pick = () => expand(selected ? '' : key);
        const granted = status === 'granted';
        return <div className="access-row" key={key}>
          <Flow row={row} selected={selected} pick={pick} local={local}/>
          {session ? <a className="link" href={href(`/session/${session}`)}>{t('access.review')}</a>
            : blocked ? <button className="link" aria-expanded={selected} onClick={pick}>{t(selected ? 'access.hide' : 'access.show')}</button>
            : <button className="link" disabled={local} aria-label={t(granted ? 'access.revokeHost' : 'access.allowHost', { host })}
                onClick={() => permit(row)}>{t(granted ? 'access.revoke' : 'access.allow')}</button>}
          {selected && <div className="access-note small" role="status">
            <p>{agent} · {host} · {t(`access.${status}`)}　{payload}</p>
            {blocked?.map(item => <p key={item.host}><code>{item.host}</code>　{t('access.blockedCount', { count: item.count })}</p>)}
          </div>}
        </div>;
      })}
      <figcaption className="small mute">{t('access.legend')}</figcaption>
    </figure>
    <section><div className="actions"><h2 className="h2">{t('access.project')}</h2><span className="small mute">{t('access.everyone')}</span></div>
      <div className="access-rules">{rules.map(rule => <div key={rule.kind}>
        <h3 className="actions"><Mark kind={rule.kind}/>{rule.title}</h3>
        {rule.items.map(item => <p key={item} className="mute">{item}</p>)}
      </div>)}</div>
    </section>
  </main>;
}
